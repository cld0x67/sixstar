use std::fs;
use std::path::Path;
use std::time::Duration;

use sixstar::ui::{
    BackupRow, Event, Page, PathTyping, SaveAction, SaveQuestion, SaveState, SavesPage, Screen,
    SetCard, SetTarget, Stage,
};
use slint::platform::Key;

use crate::common::screens::{self, SIZES};
use crate::harness::{FakeCheck, Home, Run};
use crate::opened::Opened;

/// The answer to a question of Saves that changes nothing.
const SAFE: &str = "Keep as is";
/// The backup's second line, long enough to reach under the exact time's tip.
const DETAIL: &str =
    "After playing Alpine v5  /  Shared saves copy with a long name that reaches under the tip";

pub(crate) fn page() -> Screen {
    Screen {
        page: Page::Saves,
        saves: SavesPage {
            request: 37,
            state: SaveState::Ready,
            progress: true,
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
            assert_eq!(opened.focused().as_deref(), Some(SAFE));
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

/// Without a save there is nothing to back up: the page says so, and its button waits for one.
#[test]
fn a_backup_is_offered_only_where_there_is_something_to_back_up() {
    let opened = Opened::new(&page(), SIZES[0]);
    for (progress, line) in [(false, "Nothing to back up"), (true, "No backups")] {
        let mut empty = page();
        empty.saves.rows = Vec::new();
        empty.saves.progress = progress;
        opened.display(&empty);
        opened.saying(line);
        assert_eq!(opened.control("Back up now").enabled, progress, "{line}");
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
    let play = opened.control("Play");
    assert!(play.description.contains("saves"), "{play:?}");
    assert!(!play.enabled);

    let mut busy = page();
    busy.saves = SavesPage {
        state: SaveState::Busy,
        ..SavesPage::default()
    };
    opened.display(&busy);
    opened.saying("while SixStar is busy");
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
    assert_eq!(opened.focused().as_deref(), Some(SAFE));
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
    assert_eq!(opened.focused().as_deref(), Some(SAFE));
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
        assert_eq!(opened.focused().as_deref(), Some(SAFE));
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
            assert_eq!(opened.focused().as_deref(), Some(SAFE));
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
    const RESTORED: &str = "Saves restored.";
    const BACKED_UP: &str = "Saves backed up.";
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
        assert!(!is_in_view("Back up after each game"));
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
        // The set in use, which stands at the top, is the build's own now.
        assert!(is_in_view("Alpine saves"), "{}", what("another save set"));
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
/// Play does: neither asks for paths that are chosen, or offers a control that cannot save.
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
        let holder = if a_game {
            let lock = fs::File::create(data.join("game.lock")).unwrap();
            lock.lock().unwrap();
            game = Some(lock);
            "The game was started outside this window. Close the game first."
        } else {
            let mut run = Run::start(&home, &FakeCheck::default());
            run.until("the first window", |screen| screen.stage == Stage::Ready);
            first = Some(run);
            "Another SixStar window"
        };
        let mut run = Run::start(&home, &FakeCheck::default());
        let held = run.until(
            "the folder is held",
            |screen| matches!(&screen.stage, Stage::Blocked(why) if why.contains(holder)),
        );
        let Stage::Blocked(why) = held.stage else {
            unreachable!("just seen")
        };

        run.handle(Event::OpenSaves);
        opened.display(&run.until("Saves", |screen| screen.page == Page::Saves));
        opened.text(&why);
        for name in [
            "Back up after each game",
            "Back up now",
            "Separate saves for larp (official)",
        ] {
            assert!(!opened.control(name).enabled, "{name}");
        }

        run.handle(Event::OpenMods);
        opened.display(&run.until("Mods", |screen| screen.page == Page::Mods));
        opened.text(&why);
        assert!(!opened.control("Add mod").enabled);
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

/// The acts of a backup and of a save set stand on its row: Tab goes through them in order, each
/// stands in view then, and a key and a click each do that act on that row, once.
#[test]
fn each_act_of_a_row_does_its_own_thing_once_by_key_and_click() {
    type Act = (&'static str, fn(SetTarget) -> SaveAction);
    const ON_A_BACKUP: &[Act] = &[
        ("Copy", SaveAction::Copy),
        ("Export", SaveAction::Export),
        ("Delete", SaveAction::Delete),
    ];
    const ON_A_SET: &[Act] = &[
        ("Use", SaveAction::Use),
        ("Copy", SaveAction::Copy),
        ("Rename", SaveAction::RenameStart),
        ("Export", SaveAction::Export),
        ("Delete", SaveAction::Delete),
    ];
    let opened = Opened::new(&sets_page(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.display(&sets_page());
        opened.clear_focus();
        for (row, target, acts) in [
            (
                "Shared saves from 2024-02-29 12:34:56 UTC",
                SetTarget::Backup("later".into()),
                ON_A_BACKUP,
            ),
            ("My Run", SetTarget::Named("r1".into()), ON_A_SET),
        ] {
            opened.tab_to(&format!("{} {row}", acts[0].0));
            for (index, (act, action)) in acts.iter().enumerate() {
                let name = format!("{act} {row}");
                if index > 0 {
                    opened.headless.press(Key::Tab);
                }
                opened.settle();
                let what = format!("{name} at {width}x{height}");
                assert_eq!(opened.focused().as_deref(), Some(name.as_str()), "{what}");
                let event = Event::Saves(37, action(target.clone()));
                opened.headless.press(Key::Return);
                assert_eq!(opened.events(), std::slice::from_ref(&event), "{what}");
                opened.headless.click(opened.control(&name).edges.centre());
                assert_eq!(opened.events(), [event], "{what}");
            }
        }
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
fn questions_stand_first_on_their_safe_answer_and_answer_with_the_button_pressed() {
    let mut screen = sets_page();
    screen.saves.question = Some(Box::new(SaveQuestion {
        text: "Delete My Run? It holds 3.0 KB and was copied from Shared saves, 2 days ago. This can't be undone.".into(),
        risky_text: "DELETE".into(),
        risky_name: "Delete".into(),
        card: "named:1".into(),
    }));
    let opened = Opened::new(&screen, SIZES[0]);
    assert_eq!(opened.focused().as_deref(), Some(SAFE));
    assert!(
        opened
            .words()
            .iter()
            .any(|word| word.contains("Delete My Run?"))
    );
    opened.invoke(SAFE);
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
    assert_eq!(opened.focused().as_deref(), Some(SAFE));
    opened.invoke("Use");
    assert_eq!(
        opened.events(),
        [Event::Saves(37, SaveAction::Answer(true))]
    );
}

/// Both acts of a row that ask first stand side by side: whoever closes the question of one with
/// the keyboard must not find it on the other.
#[test]
fn a_closed_question_gives_the_keyboard_back_to_the_act_that_asked() {
    let opened = Opened::new(&sets_page(), SIZES[0]);
    let asked = |risky: &str| {
        let mut asked = sets_page();
        asked.saves.question = Some(Box::new(SaveQuestion {
            text: "Do it? It costs something.".into(),
            risky_text: risky.to_uppercase(),
            risky_name: risky.into(),
            card: "named:1".into(),
        }));
        asked
    };
    for (act, risky) in [
        ("Use My Run", "Use"),
        ("Delete My Run", "Delete"),
        // Its question comes after the window of the desktop, not with the press.
        ("Export My Run", "Replace"),
        ("Delete My Run", "Delete"),
    ] {
        opened.tab_to(act);
        opened.headless.press(Key::Return);
        if risky == "Replace" {
            let mut working = sets_page();
            working.saves.state = SaveState::Working;
            opened.display(&working);
        }
        opened.display(&asked(risky));
        assert_eq!(opened.focused().as_deref(), Some(SAFE), "{act}");
        opened.headless.press(Key::Escape);
        opened.display(&sets_page());
        assert_eq!(opened.focused().as_deref(), Some(act));
    }

    // The set goes with its answer.
    opened.headless.press(Key::Return);
    opened.display(&asked("Delete"));
    let mut working = sets_page();
    working.saves.state = SaveState::Working;
    opened.display(&working);
    let mut gone = sets_page();
    gone.saves.sets.pop();
    opened.display(&gone);
    assert_eq!(opened.focused().as_deref(), Some("Import"));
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

/// Saves before the first save of a game: the set in use holds nothing.
fn empty_page() -> Screen {
    let mut empty = sets_page();
    empty.saves.rows.clear();
    empty.saves.progress = false;
    empty.saves.sets = vec![SetCard {
        key: "shared".into(),
        receipt: "shared".into(),
        title: "Shared saves".into(),
        second: "No saves yet".into(),
        in_play: true,
        progress: false,
        copy: true,
        export: true,
        ..SetCard::default()
    }];
    empty
}

#[test]
fn an_empty_save_sets_place_points_to_save_garage_and_the_import_tips_say_so() {
    let opened = Opened::new(&empty_page(), SIZES[0]);
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        opened.display(&empty_page());
        opened.assert_tidy_in_view(&format!("empty-save-sets-{width}x{height}"));
    }
    opened.headless.resize(SIZES[0].0, SIZES[0].1);
    opened.display(&empty_page());
    opened.saying("From a console: export a PC port save in ");
    opened.saying("Save Garage");
    opened.saying(", then import it here.");
    let link = opened.control("Save Garage");
    opened.headless.click(link.edges.centre());
    assert_eq!(
        opened.events(),
        [Event::Saves(37, SaveAction::OpenSaveGarage)]
    );
    opened.tab_to("Save Garage");
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::Saves(37, SaveAction::OpenSaveGarage)]
    );

    let import = opened.control("Import");
    opened.headless.point_at(import.edges.centre());
    opened.headless.advance(Duration::from_millis(450));
    opened.saying("Import a .zip, also from Save Garage");
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    let folder = opened.control("Import a folder");
    opened.headless.point_at(folder.edges.centre());
    opened.headless.advance(Duration::from_millis(450));
    opened.saying("Import a folder, also from Save Garage");
}

#[test]
fn a_set_without_progress_offers_only_what_works() {
    let opened = Opened::new(&empty_page(), SIZES[0]);
    for name in ["Copy Shared saves", "Export Shared saves", "Back up now"] {
        assert!(!opened.control(name).enabled, "{name}");
    }
    assert!(opened.control("Import").enabled);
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
    opened.saying("until the game closes");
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

/// Empty lists look like lost saves. While nobody can look at the disk the page says so, and once
/// somebody has, it goes on showing what was there.
#[test]
fn lists_nobody_could_read_are_not_shown_as_empty() {
    let unread = |state: SaveState| {
        let mut unread = sets_page();
        unread.saves = SavesPage {
            state,
            ..SavesPage::default()
        };
        unread
    };
    let opened = Opened::new(&sets_page(), SIZES[0]);
    let said = |line: &str| opened.words().iter().filter(|word| *word == line).count();
    for (name, state, line) in [
        (
            "unread-playing",
            SaveState::Playing,
            "Can't be read while playing",
        ),
        ("unread-failed", SaveState::Failed, "Can't be read now"),
        ("unread-no-game", SaveState::ChooseGame, "No game chosen"),
    ] {
        opened.display(&unread(state));
        assert_eq!(said(line), 2, "{name}: {:?}", opened.words());
        for (width, height) in SIZES {
            picture(&opened, width, height, name);
            opened.assert_tidy_in_view(name);
        }
    }
    let mut playing = sets_page();
    playing.saves.state = SaveState::Playing;
    playing.saves.seen = true;
    opened.display(&playing);
    opened.saying("After playing Alpine v5");
    playing.saves.rows.clear();
    playing.saves.sets.truncate(1);
    opened.display(&playing);
    assert_eq!(
        (
            said("No backups yet"),
            said("From a console: export a PC port save in "),
            said("Save Garage"),
            said(", then import it here."),
        ),
        (1, 1, 1, 1)
    );
}

/// A window of the desktop that never answers can be given up on, by pointer and by keyboard.
#[test]
fn the_wait_for_a_file_window_can_be_cancelled() {
    let mut waiting = sets_page();
    waiting.saves.choosing = true;
    waiting.saves.notice = Some("The file window hasn't answered yet.".into());
    let opened = Opened::new(&waiting, SIZES[0]);
    for (width, height) in SIZES {
        picture(&opened, width, height, "choosing");
        opened.assert_tidy_in_view("choosing");
    }
    let cancelled = [Event::Saves(37, SaveAction::CancelChoosing)];
    let cancel = opened.control("Stop waiting for the file window");
    opened.headless.click(cancel.edges.centre());
    assert_eq!(opened.events(), cancelled);
    opened.tab_to(&cancel.name);
    opened.headless.press(Key::Return);
    assert_eq!(opened.events(), cancelled);
}

/// Whoever backs up or replaces saves has to know which ones the game uses: that set alone says
/// so to a screen reader, and stands once, over the others.
#[test]
fn the_set_in_use_says_so_and_stands_once_over_the_others() {
    let opened = Opened::new(&sets_page(), SIZES[0]);
    let mut titles = opened.nodes();
    titles.retain(|node| {
        ["Shared saves", "Alpine saves", "My Run"]
            .iter()
            .any(|title| node.name.starts_with(title))
    });
    titles.sort_by(|one, other| one.edges.top.total_cmp(&other.edges.top));
    let names: Vec<&str> = titles.iter().map(|node| node.name.as_str()).collect();
    assert_eq!(names, ["Shared saves, in use", "Alpine saves", "My Run"]);
}

/// A name too long for its row is whole in the tip, for the pointer and for the keyboard; the last
/// of thirty sets can be reached.
#[test]
fn a_long_name_is_whole_in_its_tip_and_thirty_sets_scroll() {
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
    let name_line = titles[0].edges;
    opened.headless.point_at(name_line.centre());
    opened.settle();
    let unfolded = title_text(&opened);
    assert!(
        unfolded.iter().any(|text| !text.is_cut),
        "the whole name under the pointer: {unfolded:?}"
    );
    let tip = opened.tip().expect("the whole name's tip under the card");
    assert!(
        (tip.left - (name_line.left - 62.0)).abs() <= 2.0,
        "the tip starts at the card's left edge: {tip:?} beside {name_line:?}"
    );
    let use_button = opened.control(&format!("Use {long}")).edges;
    assert!(
        tip.top >= use_button.bottom + 10.0,
        "the tip stands under the card: {tip:?} beside {use_button:?}"
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    assert!(
        title_text(&opened).iter().all(|text| text.is_cut),
        "the whole name went with the pointer"
    );
    opened.headless.point_at(use_button.centre());
    opened.settle();
    assert!(
        title_text(&opened).iter().any(|text| !text.is_cut),
        "the whole name under Use"
    );
    let tip = opened.tip().expect("the whole name's tip on Use");
    assert!(
        (tip.left - (name_line.left - 62.0)).abs() <= 2.0,
        "Use's tip starts at the card's left edge: {tip:?} beside {name_line:?}"
    );
    assert!(
        tip.top >= use_button.bottom + 10.0,
        "Use's tip stands under the card: {tip:?} beside {use_button:?}"
    );
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    opened.clear_focus();
    opened.tab_to(&format!("Use {long}"));
    opened.settle();
    assert!(
        title_text(&opened).iter().any(|text| !text.is_cut),
        "the whole name with the keyboard"
    );
    for (width, height) in SIZES {
        picture(&opened, width, height, "long-name-by-keyboard");
        opened.assert_tidy_in_view_cutting("the whole name", |text| text.text == long);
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
    let shown = |name: &str| opened.controls().iter().any(|node| node.name == name);
    assert!(shown("Use Set 1") && !shown("Use Set 29"));
    opened.headless.scroll((900.0, 400.0), -4000.0);
    opened.settle();
    let last = opened.control("Use Set 29").edges;
    assert!(last.top >= 0.0 && last.bottom <= 680.0 + 0.1, "{last:?}");
}

/// The states of the save sets that the walk in `tour` does not show: nothing in them is cut but
/// a name too long for its row, and nothing overlaps or leaves the window.
#[test]
fn what_the_acts_on_a_save_set_bring_up_is_tidy_at_both_sizes() {
    const LONG: &str = "A Very Long Save Set Name With Wide Letters WWWW MMMM WWWW MMMM WWWW MMMM";
    let opened = Opened::new(&sets_page(), SIZES[0]);
    let mut naming = sets_page();
    naming.saves.sets[2].naming = 1;
    naming.saves.open = "named:1".into();
    naming.saves.open_serial = 1;
    let mut exported = sets_page();
    exported.saves.sets[2].done = "Exported to ~/Downloads/out.zip.".into();
    let mut refused = sets_page();
    refused.saves.sets[2].problem =
        "Remove links and special files from ~/data/save-store/00000000/named/1/files first."
            .into();
    let mut using = sets_page();
    using.saves.question = Some(Box::new(SaveQuestion {
        text: format!(
            "Use {LONG} for Shared saves? Shared saves are backed up first, then replaced. This \
             set takes their place and leaves the list."
        ),
        risky_text: "USE".into(),
        risky_name: "Use".into(),
        card: "named:1".into(),
    }));
    let mut replacing = sets_page();
    replacing.saves.question = Some(Box::new(SaveQuestion {
        text: "Replace ~/Downloads/out.zip? This overwrites the file there and can't be undone."
            .into(),
        risky_text: "REPLACE".into(),
        risky_name: "Replace".into(),
        card: "named:1".into(),
    }));
    let mut import_refused = sets_page();
    import_refused.saves.set_problem = "This save set belongs to another game.".into();
    let mut exporting_path = sets_page();
    exporting_path.saves.typing = Some(Box::new(PathTyping {
        export: true,
        why: "The file window didn't open. Type the path instead.".into(),
    }));
    let mut importing = sets_page();
    importing.saves.state = SaveState::Working;
    importing.saves.set_work = "Importing…".into();
    let mut long = sets_page();
    long.saves.sets[2].title = LONG.into();
    for (width, height) in SIZES {
        opened.headless.resize(width, height);
        for (name, screen) in [
            ("copy-naming", &naming),
            ("exported", &exported),
            ("card-refusal", &refused),
            ("use-question", &using),
            ("replace-question", &replacing),
            ("import-refusal", &import_refused),
            ("export-path", &exporting_path),
            ("importing", &importing),
            ("long-name", &long),
        ] {
            opened.display(screen);
            // What was brought up stands under the backups.
            opened
                .headless
                .scroll((f32::from(width) - 100.0, f32::from(height) * 0.6), -4000.0);
            picture(&opened, width, height, name);
            let what = format!("{name} at {width}x{height}");
            opened.assert_tidy_in_view_cutting(&what, |text| text.text == LONG);
        }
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
    opened.saying("~/page-export.zip");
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

    opened.invoke("Use My Progress copy");
    for event in opened.events() {
        run.handle(event);
    }
    let asked = run.until("the use question", |screen| screen.saves.question.is_some());
    opened.display(&asked);
    assert_eq!(opened.focused().as_deref(), Some(SAFE));
    opened.saying("Use My Progress copy for Shared saves?");
    opened.headless.press(Key::Escape);
    for event in opened.events() {
        run.handle(event);
    }
    let cancelled = run.until("cancelled", |screen| screen.saves.question.is_none());
    opened.display(&cancelled);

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
    let safety = moved
        .saves
        .rows
        .first()
        .cloned()
        .expect("the safety backup");
    assert!(safety.detail.contains("Before restore"));
    opened.invoke(&format!("Delete {} from {}", safety.set, safety.date));
    for event in opened.events() {
        run.handle(event);
    }
    let asked = run.until("the backup question", |screen| {
        screen.saves.question.is_some()
    });
    opened.display(&asked);
    assert_eq!(opened.focused().as_deref(), Some(SAFE));
    opened.invoke("Delete");
    for event in opened.events() {
        run.handle(event);
    }
    let gone = run.until("the backup gone", |screen| {
        screen.saves.state == SaveState::Ready
            && screen.saves.rows.iter().all(|row| row.id != safety.id)
    });
    opened.display(&gone);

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
    assert!(opened.nodes().iter().all(|node| node.name != "My Progress"));
    assert!(
        !home
            .folders()
            .data
            .join("save-store/00000000/named")
            .join("1")
            .exists()
    );
}

/// F1: the separate-saves switch's tip stands beside the row's name, in the free ground before
/// the switch.
#[test]
fn the_separate_saves_tip_stands_beside_its_name() {
    let opened = Opened::new(&sets_page(), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&sets_page());
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let row = opened.control("Separate saves for Alpine");
        let name = opened.text("Separate saves for Alpine");
        opened.headless.point_at(row.edges.centre());
        opened.settle();
        opened.text("This build plays the shared saves.");
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip on the switch"));
        assert!(
            tip.left >= name.ink.right + 10.0,
            "{what}: the tip is not beside the name: {tip:?} beside {name:?}"
        );
        assert!(
            tip.right <= row.edges.right - 40.0,
            "{what}: the tip reaches the switch: {tip:?} in {row:?}"
        );
        assert!(
            tip.top < name.edges.bottom && tip.bottom > name.edges.top,
            "{what}: the tip stands off the name's line: {tip:?} beside {name:?}"
        );
    }
}

/// F2, F14: the exact time of a backup stands in a tip beside its time and size, clear of the
/// row's second line; a label that already says the exact time has no tip.
#[test]
fn the_exact_time_tips_beside_the_time_clear_of_the_second_line() {
    const DATE: &str = "2024-02-29 12:34:56 UTC";
    let mut one = page();
    one.saves.rows[0].detail = DETAIL.into();
    let opened = Opened::new(&one, SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&one);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let ago = opened.text("3 hours ago");
        let size = opened
            .texts()
            .into_iter()
            .find(|text| text.text == "1.4 MB" && text.edges.right - text.edges.left > 100.0)
            .expect("the backup row's size");
        let detail = opened.text(DETAIL);
        opened.headless.point_at(ago.edges.centre());
        opened.settle();
        opened.text(DATE);
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no exact-time tip"));
        assert!(
            tip.left >= size.ink.right + 8.0,
            "{what}: the tip is not beside the time and size: {tip:?} beside {size:?}"
        );
        assert!(
            tip.bottom <= detail.edges.top + 0.5,
            "{what}: the tip reaches the second line: {tip:?} over {detail:?}"
        );
        assert!(
            !tip.overlaps(detail.edges),
            "{what}: the tip covers the second line: {tip:?} over {detail:?}"
        );
        assert!(
            !tip.overlaps(ago.edges),
            "{what}: the tip covers the time: {tip:?} over {ago:?}"
        );
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
    }
    let mut same = page();
    same.saves.rows[0].ago = DATE.into();
    opened.display(&same);
    opened.headless.point_at((1.0, 1.0));
    opened.settle();
    opened.headless.point_at(opened.text(DATE).edges.centre());
    opened.settle();
    assert!(
        opened.tip().is_none(),
        "a label that says the exact time has no tip of its own"
    );
}

/// L3: a save set's glyph that is not the first of its acts tips straight above its own glyph,
/// centred, not beside the acts at USE's or BACK UP's side; a backup row's does above its own.
#[test]
fn the_save_glyphs_tip_above_or_under_their_own_glyphs() {
    let opened = Opened::new(&sets_page(), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&sets_page());
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        for (name, tip_word) in [
            ("Delete My Run", "Delete"),
            ("Copy Shared saves", "Copy"),
            ("Export Shared saves", "Export"),
            (
                "Copy Shared saves from 2024-02-29 12:34:56 UTC",
                "Copy to save sets",
            ),
            ("Delete Shared saves from 2024-02-29 12:34:56 UTC", "Delete"),
        ] {
            let glyph = opened.control(name);
            opened.headless.point_at(glyph.edges.centre());
            opened.headless.advance(Duration::from_millis(450));
            opened.text(tip_word);
            let tip = opened
                .tip()
                .unwrap_or_else(|| panic!("{what}: no tip on {name}"));
            assert!(
                tip.bottom <= glyph.edges.top + 1.0,
                "{what}: {name}'s tip is not above its glyph: {tip:?} beside {glyph:?}"
            );
            assert!(
                (tip.centre().0 - glyph.edges.centre().0).abs() <= 1.5,
                "{what}: {name}'s tip is not centred on its glyph: {tip:?} on {glyph:?}"
            );
            opened.headless.point_at((1.0, 1.0));
            opened.settle();
        }
    }
}

/// L4: the exact time hangs on Restore's own middle while the row's second line does not reach
/// under the tip, and keeps to the first line when it does.
#[test]
fn the_exact_time_on_restore_sits_on_the_buttons_middle() {
    let opened = Opened::new(&page(), SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&page());
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let restore = opened.control("Restore Shared saves from 2024-02-29 12:34:56 UTC");
        opened.headless.point_at(restore.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        opened.text("2024-02-29 12:34:56 UTC");
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no exact-time tip"));
        assert!(
            (tip.centre().1 - restore.edges.centre().1).abs() <= 1.5,
            "{what}: the tip is not on the button's middle: {tip:?} on {restore:?}"
        );
    }
    let mut long = page();
    long.saves.rows[0].detail = DETAIL.into();
    for (width, height) in SIZES {
        opened.display(&long);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let restore = opened.control("Restore Shared saves from 2024-02-29 12:34:56 UTC");
        let detail = opened.text(DETAIL);
        opened.headless.point_at(restore.edges.centre());
        opened.headless.advance(Duration::from_millis(450));
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no exact-time tip"));
        assert!(
            tip.bottom <= detail.edges.top + 0.5,
            "{what}: the tip reaches the second line: {tip:?} over {detail:?}"
        );
    }
}

/// F13: the cancel glyph of the file-window wait tips left of it, clear of the card below.
#[test]
fn the_wait_for_a_file_window_tips_left_of_its_cancel() {
    let mut waiting = sets_page();
    waiting.saves.choosing = true;
    waiting.saves.notice = Some("The file window hasn't answered yet.".into());
    let opened = Opened::new(&waiting, SIZES[0]);
    for (width, height) in SIZES {
        opened.display(&waiting);
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.clear_focus();
        opened.settle();
        let what = format!("{width}x{height}");
        let cancel = opened.control("Stop waiting for the file window");
        opened.headless.point_at(cancel.edges.centre());
        opened.settle();
        opened.text("Cancel");
        let tip = opened
            .tip()
            .unwrap_or_else(|| panic!("{what}: no tip on the cancel"));
        assert!(
            tip.right <= cancel.edges.left + 0.5,
            "{what}: the tip is not left of the cancel: {tip:?} beside {cancel:?}"
        );
        let waiting_line = opened
            .texts()
            .into_iter()
            .find(|text| text.text.starts_with("Waiting for the file window"))
            .unwrap_or_else(|| panic!("{what}: no waiting line"));
        assert!(
            !tip.overlaps(waiting_line.ink),
            "{what}: the tip covers the waiting line: {tip:?} over {waiting_line:?}"
        );
        assert!(
            tip.left >= waiting_line.ink.right,
            "{what}: the tip starts before the waiting line: {tip:?} beside {waiting_line:?}"
        );
        let export = opened.control("Export Shared saves");
        assert!(
            !tip.overlaps(export.edges),
            "{what}: the tip covers the top card's export: {tip:?} over {export:?}"
        );
    }
}

/// F8: the status line comes and goes without moving the controls of the page.
#[test]
fn the_status_line_comes_and_goes_without_moving_the_page() {
    const NAMES: [&str; 5] = [
        "Back up now",
        "Back up after each game",
        "Separate saves for Alpine",
        "Import",
        "Use My Run",
    ];
    let opened = Opened::new(&sets_page(), SIZES[0]);
    for (width, height) in SIZES {
        let mut shown = sets_page();
        shown.saves.notice = Some("Saves backed up.".into());
        opened.display(&sets_page());
        opened.headless.resize(width, height);
        opened.headless.point_at((1.0, 1.0));
        opened.settle();
        let what = format!("{width}x{height}");
        let before = NAMES.map(|name| opened.control(name).edges);
        opened.display(&shown);
        opened.text("Saves backed up.");
        let after = NAMES.map(|name| opened.control(name).edges);
        for ((name, before), after) in NAMES.iter().zip(&before).zip(&after) {
            assert!(
                (before.left - after.left).abs() < 0.5 && (before.top - after.top).abs() < 0.5,
                "{what}: {name} moved from {before:?} to {after:?}"
            );
        }
        shown.saves.notice = None;
        opened.display(&shown);
        let gone = NAMES.map(|name| opened.control(name).edges);
        for ((name, before), gone) in NAMES.iter().zip(&before).zip(&gone) {
            assert!(
                (before.left - gone.left).abs() < 0.5 && (before.top - gone.top).abs() < 0.5,
                "{what}: {name} moved from {before:?} to {gone:?}"
            );
        }
    }
}

/// F6: in a scrolled list the keyboard's rename tip goes with the glyph it showed on, and the
/// first Escape closes the name box that took its place.
#[test]
fn the_first_escape_closes_the_rename_box_in_a_scrolled_list() {
    let mut many = sets_page();
    many.saves.rows.clear();
    many.saves.sets = vec![SetCard {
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
        many.saves.sets.push(SetCard {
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
    let opened = Opened::new(&many, SIZES[0]);
    opened.display(&many);
    opened.headless.point_at((1.0, 1.0));
    opened.clear_focus();
    opened.settle();
    opened.tab_to("Rename Set 29");
    opened.settle();
    assert!(
        opened.tip().is_some(),
        "the keyboard's tip shows on the rename glyph"
    );
    opened.headless.press(Key::Return);
    assert_eq!(
        opened.events(),
        [Event::Saves(
            37,
            SaveAction::RenameStart(SetTarget::Named("r29".into()))
        )]
    );
    let mut naming = many.clone();
    naming.saves.sets[29].naming = 2;
    naming.saves.open = "named:29".into();
    naming.saves.open_serial += 1;
    opened.window.display(&naming);
    assert_eq!(opened.focused().as_deref(), Some("Set name"));
    assert!(
        opened.tip().is_none(),
        "the rename tip went with its glyph, so the first Escape closes the box"
    );
    opened.headless.press(Key::Escape);
    assert_eq!(
        opened.events(),
        [Event::Saves(
            37,
            SaveAction::CancelNaming(SetTarget::Named("r29".into()))
        )]
    );
}
