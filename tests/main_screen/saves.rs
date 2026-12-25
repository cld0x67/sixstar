use std::fs;
use std::path::Path;

use sixstar::ui::{
    BackupRow, Event, Page, PathTyping, SaveAction, SaveQuestion, SaveState, SavesPage, Screen,
    SetCard, SetTarget, Stage,
};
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
                    ago: "3 hours ago".into(),
                    bytes: 1_500_000,
                    detail: "After playing Alpine v5".into(),
                    set: "Shared saves".into(),
                    work: String::new(),
                    problem: String::new(),
                    done: String::new(),
                },
                BackupRow {
                    id: "earlier".into(),
                    date: "2024-02-28 11:23:45 UTC".into(),
                    ago: "1 day ago".into(),
                    bytes: 42,
                    detail: "Before Alpine v4".into(),
                    set: "Alpine saves".into(),
                    work: String::new(),
                    problem: String::new(),
                    done: String::new(),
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
        ago: format!("{} days ago", 30 - day),
        bytes: 42,
        detail: "Manual Alpine".into(),
        set: "Shared saves".into(),
        work: String::new(),
        problem: String::new(),
        done: String::new(),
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
            "The game is running from another SixStar window, Steam or Lutris. Close it there \
             first."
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

fn sets_page() -> Screen {
    let mut screen = page();
    screen.saves.progress = true;
    screen.saves.sets = vec![
        SetCard {
            key: "shared".into(),
            receipt: "shared".into(),
            title: "Shared saves".into(),
            second: "1.4 MB  /  In use".into(),
            in_play: true,
            progress: true,
            copy: true,
            export: true,
            ..SetCard::default()
        },
        SetCard {
            key: "own:alpine".into(),
            receipt: "own:alpine:o1".into(),
            title: "Alpine saves".into(),
            second: "2.0 MB".into(),
            progress: true,
            copy: true,
            export: true,
            delete: true,
            ..SetCard::default()
        },
        SetCard {
            key: "named:1".into(),
            receipt: "named:r1".into(),
            title: "My Run".into(),
            second: "3.0 KB  /  Copied from Shared saves, 2 days ago".into(),
            progress: true,
            copy: true,
            rename: true,
            export: true,
            delete: true,
            use_right: true,
            ..SetCard::default()
        },
    ];
    screen
}

fn picture(opened: &Opened, width: u16, height: u16, name: &str) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("save-sets-pictures");
    fs::create_dir_all(&dir).unwrap();
    opened.headless.resize(width, height);
    opened.settle();
    opened
        .headless
        .picture(width, height)
        .write(&dir.join(format!("{name}-{width}x{height}.ppm")));
}

#[test]
fn cards_open_by_click_and_key_one_at_a_time_and_keep_the_right_button() {
    let opened = Opened::new(&sets_page(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.display(&sets_page());
        opened.clear_focus();
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name == "Copy My Run")
        );
        opened.invoke("Use My Run");
        assert_eq!(
            opened.events(),
            [Event::Saves(
                37,
                SaveAction::Use(SetTarget::Named("r1".into()))
            )]
        );
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name == "Copy My Run")
        );

        let first = "Backup Shared saves from 2024-02-29 12:34:56 UTC";
        let second = "Backup Alpine saves from 2024-02-28 11:23:45 UTC";
        let second_top = opened.control(second).edges.top;
        opened.headless.click(opened.control(first).edges.centre());
        opened.settle();
        let opened_first = "Copy Shared saves from 2024-02-29 12:34:56 UTC";
        for name in [
            opened_first,
            "Export Shared saves from 2024-02-29 12:34:56 UTC",
            "Delete Shared saves from 2024-02-29 12:34:56 UTC",
        ] {
            assert!(
                opened.controls().iter().any(|node| node.name == name),
                "{name} at {width}x{height}"
            );
        }
        let moved = opened.control(second).edges.top;
        assert!(
            moved > second_top + 10.0,
            "{width}x{height}: cards below did not move down: {second_top} to {moved}"
        );
        // One card open across both lists.
        opened
            .headless
            .click(opened.control("My Run").edges.centre());
        opened.settle();
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name == opened_first)
        );
        assert!(
            opened
                .controls()
                .iter()
                .any(|node| node.name == "Copy My Run")
        );
        opened
            .headless
            .click(opened.control("My Run").edges.centre());
        opened.settle();
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name == "Copy My Run")
        );

        // RESTORE works without opening its card.
        opened.display(&sets_page());
        opened.invoke("Restore Shared saves from 2024-02-29 12:34:56 UTC");
        assert_eq!(opened.focused().as_deref(), Some("Cancel"));
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name == opened_first)
        );
        opened.headless.press(Key::Escape);
        opened.settle();
        assert_eq!(
            opened.focused().as_deref(),
            Some("Restore Shared saves from 2024-02-29 12:34:56 UTC")
        );

        // The keyboard stops at the card, its right button, then its second line; Escape closes.
        opened.display(&sets_page());
        opened.clear_focus();
        opened.tab_to("My Run");
        opened.headless.press(Key::Space);
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some("My Run"));
        for expected in [
            "Use My Run",
            "Copy My Run",
            "Rename My Run",
            "Export My Run",
            "Delete My Run",
        ] {
            opened.headless.press(Key::Tab);
            assert_eq!(opened.focused().as_deref(), Some(expected));
        }
        opened.headless.press(Key::Escape);
        opened.settle();
        assert_eq!(opened.focused().as_deref(), Some("My Run"));
        assert!(
            !opened
                .controls()
                .iter()
                .any(|node| node.name == "Copy My Run")
        );
    }
}

#[test]
fn a_name_box_takes_the_whole_name_and_keeps_its_refusal_and_keys() {
    let opened = Opened::new(&sets_page(), SIZES[0]);
    let mut naming = sets_page();
    naming.saves.sets[2].naming = 1;
    naming.saves.open = "named:1".into();
    naming.saves.open_serial = 2;
    opened.display(&naming);
    assert_eq!(opened.focused().as_deref(), Some("Set name"));
    assert_eq!(opened.field("Set name").value, "My Run");
    opened.headless.type_text("Other Run");
    assert_eq!(opened.field("Set name").value, "Other Run");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::Saves(
            37,
            SaveAction::Rename(SetTarget::Named("r1".into()), "Other Run".into())
        )]
    );
    opened.headless.press(Key::Escape);
    assert_eq!(
        opened.events(),
        [Event::Saves(
            37,
            SaveAction::CancelNaming(SetTarget::Named("r1".into()))
        )]
    );

    let mut renaming = sets_page();
    renaming.saves.sets[2].naming = 2;
    renaming.saves.sets[2].rename_problem = "That name is taken. Pick another.".into();
    renaming.saves.open = "named:1".into();
    renaming.saves.open_serial = 3;
    opened.display(&renaming);
    assert_eq!(opened.field("Set name").value, "My Run");
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word == "That name is taken. Pick another.")
    );
    opened.headless.type_text("Taken");
    let edited = opened.events();
    assert!(!edited.is_empty(), "typing in the box was not reported");
    assert!(
        edited.iter().all(|event| matches!(
            event,
            Event::Saves(37, SaveAction::NameEdited(SetTarget::Named(_)))
        )),
        "{edited:?}"
    );
    assert_eq!(opened.field("Set name").value, "Taken");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::Saves(
            37,
            SaveAction::Rename(SetTarget::Named("r1".into()), "Taken".into())
        )]
    );
    opened.headless.press(Key::Escape);
    assert_eq!(
        opened.events(),
        [Event::Saves(
            37,
            SaveAction::CancelNaming(SetTarget::Named("r1".into()))
        )]
    );
    opened.display(&sets_page());
    assert!(
        opened
            .controls()
            .iter()
            .any(|node| node.name == "Rename My Run")
    );
    opened.invoke("Rename My Run");
    assert_eq!(
        opened.events(),
        [Event::Saves(
            37,
            SaveAction::RenameStart(SetTarget::Named("r1".into()))
        )]
    );
}

#[test]
fn questions_stand_first_as_cancel_and_answer_with_the_button_pressed() {
    let mut screen = sets_page();
    screen.saves.question = Some(Box::new(SaveQuestion {
        text: "Delete My Run? It holds 3.0 KB and was copied from Shared saves, 2 days ago. It was never played. This can't be undone.".into(),
        risky_text: "DELETE".into(),
        risky_name: "Delete".into(),
        card: "named:1".into(),
    }));
    let opened = Opened::new(&screen, SIZES[0]);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    let cancel = opened.control("Cancel").edges;
    let risky = opened.control("Delete").edges;
    assert!(cancel.left < risky.left);
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word.contains("Delete My Run?"))
    );
    opened.invoke("Cancel");
    assert_eq!(
        opened.events(),
        [Event::Saves(37, SaveAction::Answer(false))]
    );
    opened.invoke("Delete");
    assert_eq!(
        opened.events(),
        [Event::Saves(37, SaveAction::Answer(true))]
    );
    screen.saves.question = Some(Box::new(SaveQuestion {
        text:
            "Use My Run for Shared saves? Shared saves has saves, and a backup of it is made first."
                .into(),
        risky_text: "USE".into(),
        risky_name: "Use".into(),
        card: "named:1".into(),
    }));
    opened.display(&screen);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened.invoke("Use");
    assert_eq!(
        opened.events(),
        [Event::Saves(37, SaveAction::Answer(true))]
    );
}

#[test]
fn typed_paths_take_enter_escape_and_the_chooser_again() {
    let opened = Opened::new(&sets_page(), SIZES[0]);
    let mut export = sets_page();
    export.saves.typing = Some(Box::new(PathTyping {
        export: true,
        why: "The file window didn't open. Type the path instead.".into(),
    }));
    opened.display(&export);
    assert_eq!(opened.focused().as_deref(), Some("Export path"));
    assert_eq!(opened.field("Export path").value, "");
    opened.headless.type_text("/home/x/out.zip");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::Saves(
            37,
            SaveAction::ExportPath("/home/x/out.zip".into())
        )]
    );

    opened.display(&sets_page());
    assert!(
        !opened
            .controls()
            .iter()
            .any(|node| node.name == "Choose export path")
    );
    opened.display(&export);
    assert_eq!(opened.focused().as_deref(), Some("Export path"));
    opened.headless.press(Key::Escape);
    assert_eq!(
        opened.events(),
        [Event::Saves(37, SaveAction::CancelTyping)]
    );
    opened.display(&sets_page());
    opened.display(&export);
    opened.invoke("Choose export path");
    assert_eq!(
        opened.events(),
        [Event::Saves(37, SaveAction::ExportDialog)]
    );

    let mut import = sets_page();
    import.saves.typing = Some(Box::new(PathTyping {
        export: false,
        why: "The file window didn't open. Type the path instead.".into(),
    }));
    opened.display(&sets_page());
    opened.display(&import);
    assert_eq!(opened.focused().as_deref(), Some("Import path"));
    opened.headless.type_text("/home/x/in.zip");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::Saves(
            37,
            SaveAction::ImportPath("/home/x/in.zip".into())
        )]
    );
    opened.display(&sets_page());
    opened.display(&import);
    opened.invoke("Choose import path");
    assert_eq!(
        opened.events(),
        [Event::Saves(37, SaveAction::ImportChoose)]
    );

    let mut notice = sets_page();
    notice.saves.set_problem =
        "This save set belongs to another game (11111111), not this one (00000000).".into();
    notice.saves.set_work = "Importing...".into();
    opened.display(&notice);
    let words = opened.words();
    assert!(words.iter().any(|word| word.contains("another game")));
    assert!(words.iter().any(|word| word == "Importing..."));
}

#[test]
fn a_set_without_progress_offers_only_what_works() {
    let mut empty = sets_page();
    empty.saves.rows.clear();
    empty.saves.progress = false;
    empty.saves.sets = vec![SetCard {
        key: "shared".into(),
        receipt: "shared".into(),
        title: "Shared saves".into(),
        second: "No saves yet.  /  In use".into(),
        in_play: true,
        progress: false,
        copy: true,
        export: true,
        ..SetCard::default()
    }];
    let opened = Opened::new(&empty, SIZES[0]);
    opened
        .headless
        .click(opened.control("Shared saves").edges.centre());
    opened.settle();
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word.starts_with("No saves yet."))
    );
    assert!(!opened.control("Copy Shared saves").enabled);
    assert!(!opened.control("Export Shared saves").enabled);
}

#[test]
fn working_and_playing_dim_every_button_and_name_the_game() {
    let mut working = sets_page();
    working.saves.state = SaveState::Working;
    working.saves.sets[2].work = "Copying...".into();
    let opened = Opened::new(&working, SIZES[0]);
    assert!(opened.words().iter().any(|word| word == "Copying..."));
    for name in [
        "Back up now",
        "Back up after each game",
        "Import",
        "Import a folder",
        "Use My Run",
        "Restore Shared saves from 2024-02-29 12:34:56 UTC",
        "Separate saves for Alpine",
    ] {
        assert!(!opened.control(name).enabled, "{name}");
    }
    let mut playing = sets_page();
    playing.saves.state = SaveState::Playing;
    opened.display(&playing);
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word == "Save changes are unavailable until the game closes.")
    );
    for name in [
        "Back up now",
        "Back up after each game",
        "Import",
        "Import a folder",
        "Use My Run",
        "Separate saves for Alpine",
    ] {
        assert!(!opened.control(name).enabled, "{name} while playing");
    }
}

#[test]
fn cards_stand_in_order_and_the_set_in_play_carries_the_pink_bar() {
    let opened = Opened::new(&sets_page(), SIZES[0]);
    let names: Vec<String> = opened
        .controls()
        .into_iter()
        .map(|node| node.name)
        .collect();
    let index = |name: &str| names.iter().position(|one| one == name).unwrap();
    assert!(index("Shared saves") < index("Alpine saves"));
    assert!(index("Alpine saves") < index("My Run"));
    let picture = opened.headless.picture(1000, 680);
    let shared = opened.control("Shared saves").edges;
    let own = opened.control("Alpine saves").edges;
    let x = shared.left as usize + 1;
    let y = shared.centre().1 as usize;
    assert_eq!(
        picture.pixel(x, y),
        [0xFD, 0x8A, 0xB4],
        "the shared set in play"
    );
    let x = own.left as usize + 1;
    let y = own.centre().1 as usize;
    assert_ne!(picture.pixel(x, y), [0xFD, 0x8A, 0xB4], "a set out of play");
}

#[test]
fn long_names_cut_and_unfold_narrow_stacks_and_thirty_sets_scroll() {
    let long =
        "A Very Long Save Set Name With Wide Letters WWWW MMMM WWWW MMMM WWWW MMMM".to_string();
    assert!(long.chars().count() <= 80);
    let mut one = sets_page();
    one.saves.sets[2].title.clone_from(&long);
    one.saves.sets[2].second = "3.0 KB  /  Copied from Shared saves, 2 days ago".into();
    let opened = Opened::new(&one, SIZES[0]);
    let title_text = |opened: &Opened| -> Vec<_> {
        opened
            .texts()
            .into_iter()
            .filter(|text| text.text == long)
            .collect()
    };
    opened.display(&one);
    let titles = title_text(&opened);
    assert!(!titles.is_empty());
    assert!(titles.iter().all(|text| text.is_cut), "{titles:?}");
    let card = opened.control(&long);
    opened.headless.point_at(card.edges.centre());
    opened.settle();
    let unfolded = title_text(&opened);
    assert!(
        unfolded.iter().any(|text| !text.is_cut),
        "the whole name under the pointer: {unfolded:?}"
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert!(
        title_text(&opened).iter().all(|text| text.is_cut),
        "the whole name went with the pointer"
    );
    opened.clear_focus();
    opened.tab_to(&long);
    opened.settle();
    assert!(
        title_text(&opened).iter().any(|text| !text.is_cut),
        "the whole name with the keyboard"
    );

    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.display(&sets_page());
        let title = opened.text("My Run").edges;
        let second = opened
            .text("3.0 KB  /  Copied from Shared saves, 2 days ago")
            .edges;
        if width <= 760 {
            assert!(
                second.top + 0.5 >= title.bottom,
                "the second text at {width} stands under the first: {title:?} {second:?}"
            );
        } else {
            assert!(
                title.top < second.bottom && second.top < title.bottom,
                "the second text at {width} stands beside the first: {title:?} {second:?}"
            );
        }
    }

    let mut thirty = sets_page();
    thirty.saves.rows.clear();
    thirty.saves.sets = vec![SetCard {
        key: "shared".into(),
        receipt: "shared".into(),
        title: "Shared saves".into(),
        second: "1.4 MB  /  In use".into(),
        in_play: true,
        progress: true,
        copy: true,
        export: true,
        ..SetCard::default()
    }];
    for number in 1..30 {
        thirty.saves.sets.push(SetCard {
            key: format!("named:{number}"),
            receipt: format!("named:r{number}"),
            title: format!("Set {number}"),
            second: "1.0 KB  /  Imported just now".into(),
            progress: true,
            copy: true,
            rename: true,
            export: true,
            delete: true,
            use_right: true,
            ..SetCard::default()
        });
    }
    opened.headless.resize(1000, 680);
    opened.display(&thirty);
    assert!(opened.controls().iter().any(|node| node.name == "Set 1"));
    opened.headless.scroll((900.0, 400.0), -4000.0);
    opened.settle();
    let last = opened.control("Set 29").edges;
    assert!(last.top >= 0.0 && last.bottom <= 680.0 + 0.1, "{last:?}");
}

#[test]
fn pictures_of_every_save_sets_state_at_both_sizes() {
    let opened = Opened::new(&sets_page(), SIZES[0]);
    let mut empty = sets_page();
    empty.saves.rows.clear();
    empty.saves.progress = false;
    empty.saves.sets = vec![SetCard {
        key: "shared".into(),
        receipt: "shared".into(),
        title: "Shared saves".into(),
        second: "No saves yet.  /  In use".into(),
        in_play: true,
        progress: false,
        copy: true,
        export: true,
        ..SetCard::default()
    }];
    let mut naming = sets_page();
    naming.saves.sets[2].naming = 1;
    naming.saves.open = "named:1".into();
    naming.saves.open_serial = 1;
    let mut renaming = sets_page();
    renaming.saves.sets[2].naming = 2;
    renaming.saves.sets[2].rename_problem = "That name is taken. Pick another.".into();
    let mut exported = sets_page();
    exported.saves.sets[2].done = "Exported to ~/Downloads/out.zip.".into();
    let mut refused = sets_page();
    refused.saves.sets[2].problem =
        "Remove links and special files from ~/data/save-store/00000000/named/1/files first."
            .into();
    let mut deleting = sets_page();
    deleting.saves.question = Some(Box::new(SaveQuestion {
        text: "Delete My Run? It holds 3.0 KB and was copied from Shared saves, 2 days ago. It was never played. This can't be undone.".into(),
        risky_text: "DELETE".into(),
        risky_name: "Delete".into(),
        card: "named:1".into(),
    }));
    let mut using = sets_page();
    using.saves.question = Some(Box::new(SaveQuestion {
        text:
            "Use My Run for Shared saves? Shared saves has saves, and a backup of it is made first."
                .into(),
        risky_text: "USE".into(),
        risky_name: "Use".into(),
        card: "named:1".into(),
    }));
    let mut import_refused = sets_page();
    import_refused.saves.set_problem =
        "This save set belongs to another game (11111111), not this one (00000000).".into();
    let mut exporting_path = sets_page();
    exporting_path.saves.typing = Some(Box::new(PathTyping {
        export: true,
        why: "The file window didn't open. Type the path instead.".into(),
    }));
    let mut importing_path = sets_page();
    importing_path.saves.typing = Some(Box::new(PathTyping {
        export: false,
        why: "The file window didn't open. Type the path instead.".into(),
    }));
    let mut importing = sets_page();
    importing.saves.state = SaveState::Working;
    importing.saves.set_work = "Importing...".into();
    let mut playing = sets_page();
    playing.saves.state = SaveState::Playing;
    let cards = sets_page();
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (name, screen) in [
            ("empty", &empty),
            ("cards", &cards),
            ("copy-naming", &naming),
            ("rename-refused", &renaming),
            ("exported", &exported),
            ("card-refusal", &refused),
            ("delete-question", &deleting),
            ("use-question", &using),
            ("import-refusal", &import_refused),
            ("export-path", &exporting_path),
            ("import-path", &importing_path),
            ("importing", &importing),
            ("playing", &playing),
        ] {
            opened.display(screen);
            picture(&opened, width, height, name);
        }
        opened.display(&sets_page());
        opened
            .headless
            .click(opened.control("Shared saves").edges.centre());
        opened.settle();
        picture(&opened, width, height, "set-open");
        opened.display(&sets_page());
        opened.headless.click(
            opened
                .control("Backup Shared saves from 2024-02-29 12:34:56 UTC")
                .edges
                .centre(),
        );
        opened.settle();
        picture(&opened, width, height, "backup-open");

        let mut long = sets_page();
        long.saves.sets[2].title =
            "A Very Long Save Set Name With Wide Letters WWWW MMMM WWWW MMMM WWWW MMMM".into();
        opened.display(&long);
        let card = opened
            .control("A Very Long Save Set Name With Wide Letters WWWW MMMM WWWW MMMM WWWW MMMM");
        opened.headless.point_at(card.edges.centre());
        opened.settle();
        picture(&opened, width, height, "long-name");
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }
}

#[test]
fn the_real_page_copies_renames_exports_imports_uses_and_deletes() {
    let home = Home::new("saves-real-road");
    let mut settings = home.settings();
    settings.game_folder = Some(home.game_folder("trail"));
    settings.game_exe = Some(home.exe("trail/game.exe"));
    settings.save(&home.folders().config).unwrap();
    let slot = home.folders().data.join("game/data/00000000/saves");
    fs::create_dir_all(&slot).unwrap();
    fs::write(slot.join("slot"), b"progress").unwrap();
    let mut run = Run::start(&home, &FakeCheck::default());
    run.handle(Event::OpenSaves);
    let initial = run.until("Saves", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.sets.iter().any(|set| set.progress)
    });
    let opened = Opened::new(&initial, SIZES[0]);
    opened
        .headless
        .click(opened.control("Shared saves").edges.centre());
    opened.settle();
    opened.invoke("Copy Shared saves");
    for event in opened.events() {
        run.handle(event);
    }
    let copied = run.until("copied", |screen| {
        screen.saves.sets.iter().any(|set| set.naming == 1)
    });
    opened.display(&copied);
    assert_eq!(opened.field("Set name").value, "Shared saves copy");
    opened.headless.type_text("My Progress");
    opened.headless.press(Key::Return);
    for event in opened.events() {
        run.handle(event);
    }
    let renamed = run.until("renamed", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|set| set.title == "My Progress" && set.naming == 0)
    });
    opened.display(&renamed);
    if !opened
        .controls()
        .iter()
        .any(|node| node.name == "Export My Progress")
    {
        opened
            .headless
            .click(opened.control("My Progress").edges.centre());
        opened.settle();
    }
    opened.invoke("Export My Progress");
    for event in opened.events() {
        run.handle(event);
    }
    let export_path = run.until("the export box", |screen| {
        screen
            .saves
            .typing
            .as_ref()
            .is_some_and(|typed| typed.export)
    });
    opened.display(&export_path);
    let out = home.root.join("page-export.zip");
    opened.headless.type_text(&out.display().to_string());
    opened.headless.press(Key::Return);
    for event in opened.events() {
        run.handle(event);
    }
    let exported = run.until("exported", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|set| set.title == "My Progress" && set.done.contains("page-export.zip"))
    });
    opened.display(&exported);
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word == "Exported to ~/page-export.zip.")
    );
    assert!(out.exists());

    opened.invoke("Import");
    for event in opened.events() {
        run.handle(event);
    }
    let import_path = run.until("the import box", |screen| {
        screen
            .saves
            .typing
            .as_ref()
            .is_some_and(|typed| !typed.export)
    });
    opened.display(&import_path);
    opened.headless.type_text(&out.display().to_string());
    opened.headless.press(Key::Return);
    for event in opened.events() {
        run.handle(event);
    }
    let imported = run.until("imported", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|set| set.naming == 1 && set.second.contains("Imported"))
    });
    opened.display(&imported);
    assert_eq!(opened.field("Set name").value, "My Progress copy");
    opened.headless.press(Key::Escape);
    for event in opened.events() {
        run.handle(event);
    }
    let named = run.until("the import named", |screen| {
        screen.saves.sets.iter().all(|set| set.naming == 0)
    });
    opened.display(&named);
    assert!(opened.control("My Progress copy").edges.left >= 0.0);

    opened.invoke("Use My Progress copy");
    for event in opened.events() {
        run.handle(event);
    }
    let asked = run.until("the use question", |screen| screen.saves.question.is_some());
    opened.display(&asked);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word.contains("Use My Progress copy for Shared saves?"))
    );
    opened.headless.press(Key::Escape);
    for event in opened.events() {
        run.handle(event);
    }
    let cancelled = run.until("cancelled", |screen| screen.saves.question.is_none());
    opened.display(&cancelled);
    assert!(opened.control("My Progress copy").edges.left >= 0.0);

    opened.invoke("Use My Progress copy");
    for event in opened.events() {
        run.handle(event);
    }
    let asked = run.until("the use question again", |screen| {
        screen.saves.question.is_some()
    });
    opened.display(&asked);
    opened.invoke("Use");
    for event in opened.events() {
        run.handle(event);
    }
    let moved = run.until("moved", |screen| {
        screen.saves.state == SaveState::Ready
            && screen
                .saves
                .sets
                .iter()
                .all(|set| set.title != "My Progress copy")
    });
    opened.display(&moved);
    assert!(opened.words().iter().any(|word| word.contains("In use")));
    let safety = moved
        .saves
        .rows
        .first()
        .cloned()
        .expect("the safety backup");
    assert!(safety.detail.contains("Before restore"));
    let backup_name = format!("Backup {} from {}", safety.set, safety.date);
    opened
        .headless
        .click(opened.control(&backup_name).edges.centre());
    opened.settle();
    opened.invoke(&format!("Delete {} from {}", safety.set, safety.date));
    for event in opened.events() {
        run.handle(event);
    }
    let asked = run.until("the backup question", |screen| {
        screen.saves.question.is_some()
    });
    opened.display(&asked);
    assert_eq!(opened.focused().as_deref(), Some("Cancel"));
    opened.invoke("Delete");
    for event in opened.events() {
        run.handle(event);
    }
    let gone = run.until("the backup gone", |screen| {
        screen.saves.state == SaveState::Ready
            && screen.saves.rows.iter().all(|row| row.id != safety.id)
    });
    opened.display(&gone);

    if !opened
        .controls()
        .iter()
        .any(|node| node.name == "Delete My Progress")
    {
        opened
            .headless
            .click(opened.control("My Progress").edges.centre());
        opened.settle();
    }
    opened.invoke("Delete My Progress");
    for event in opened.events() {
        run.handle(event);
    }
    let asked = run.until("the named delete question", |screen| {
        screen.saves.question.is_some()
    });
    opened.display(&asked);
    opened.invoke("Delete");
    for event in opened.events() {
        run.handle(event);
    }
    let deleted = run.until("the named set gone", |screen| {
        screen.saves.state == SaveState::Ready
            && screen
                .saves
                .sets
                .iter()
                .all(|set| set.title != "My Progress")
    });
    opened.display(&deleted);
    assert!(
        opened
            .controls()
            .iter()
            .all(|node| node.name != "My Progress")
    );
    assert!(
        !home
            .folders()
            .data
            .join("save-store/00000000/named")
            .join("1")
            .exists()
    );
}
