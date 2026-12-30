use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sixstar::engine::find::{Gone, Look};
use sixstar::engine::hardware::Maker;
use sixstar::engine::saves::{Kind, Saves};
use sixstar::engine::state::{Profile, State};
use sixstar::ui::{
    BuildRef, Event, Page, SaveAction, SaveState, SavesPage, Screen, SetTarget, Stage, Which,
};

use super::{FakeCheck, Home, Run, keep, parts, picked, ready, say};

#[test]
fn saves_before_a_game_is_chosen_creates_nothing() {
    let home = Home::new("saves-choose");
    let data = home.folders().data;
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("ready to play", |screen| screen.stage == Stage::Ready);
    run.handle(Event::OpenSaves);
    let shown = run.until("saves page without a game", |screen| {
        screen.page == sixstar::ui::Page::Saves && screen.saves.state == SaveState::ChooseGame
    });
    assert_eq!(shown.saves.rows, []);
    assert!(!data.exists(), "the saves page created the data folder");
}

#[test]
fn actual_window_end_protects_both_sides_of_a_start() {
    for (status, stop) in [(0, false), (3, false), (0, true)] {
        let home = Home::new("saves-end");
        keep(&home, &picked(&home));
        let folder = home.folders().data.join("game/data/00000000/saves");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("slot"), b"old").unwrap();
        let end = if stop {
            "exec sleep 1000".into()
        } else {
            format!("echo '[larp exited with code {status}]'; exit {status}")
        };
        say(
            &home,
            "stand-in.sh",
            &format!("printf current > data/00000000/saves/slot; {end}"),
        );
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        run.handle(Event::Play);
        if stop {
            run.until("game running", |screen| {
                matches!(screen.stage, Stage::Running(_))
            });
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while fs::read(folder.join("slot")).unwrap() != b"current" {
                assert!(std::time::Instant::now() < limit);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            run.handle(Event::Stop);
        }
        run.until("game ended and final inventory loaded", |screen| {
            matches!(
                screen.stage,
                Stage::Closed | Stage::Stopped | Stage::Crashed(_)
            ) && screen.saves.rows.len() == 2
        });
        drop(run);
        let mut state = State::open(home.folders()).unwrap();
        let saves = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
        let actual: Vec<_> = saves
            .list()
            .unwrap()
            .into_iter()
            .map(|row| {
                (
                    row.kind,
                    fs::read(row.contents().join("saves/slot")).unwrap(),
                )
            })
            .collect();
        assert_eq!(
            actual,
            [
                (Kind::AfterGame, b"current".to_vec()),
                (Kind::BeforeVersion, b"old".to_vec())
            ]
        );
    }
}

/// A backup after a game that failed is said beside Play too, with how that game ended, until a
/// backup is made.
#[test]
fn a_failed_backup_after_a_game_is_said_beside_play_until_one_is_made() {
    use std::os::unix::fs::PermissionsExt;

    const WHY: &str = "Couldn't access the save files. Check the folder permissions.";
    for status in [0, 3] {
        let home = Home::new("saves-no-backup");
        keep(&home, &picked(&home));
        let data = home.folders().data;
        let folder = data.join("game/data/00000000/saves");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("slot"), b"old").unwrap();
        say(
            &home,
            "stand-in.sh",
            &format!(
                "printf new > data/00000000/saves/slot; \
                 chmod 500 ../save-store/00000000/backups; \
                 echo '[larp exited with code {status}]'; exit {status}"
            ),
        );
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        run.handle(Event::Play);
        let ended = run.until("the backup failed", |screen| {
            screen.no_backup.is_some() && screen.saves.state == SaveState::Ready
        });
        assert_eq!(ended.no_backup.as_deref(), Some(WHY));
        assert_eq!(ended.saves.notice.as_deref(), Some(WHY));
        assert_eq!(
            matches!(ended.stage, Stage::Crashed(_)),
            status == 3,
            "{:?}",
            ended.stage
        );
        assert!(status == 3 || ended.stage == Stage::Closed);

        let backups = data.join("save-store/00000000/backups");
        fs::set_permissions(&backups, fs::Permissions::from_mode(0o700)).unwrap();
        run.handle(Event::OpenSaves);
        let page = run.until("Saves", |screen| {
            screen.page == sixstar::ui::Page::Saves && screen.saves.state == SaveState::Ready
        });
        run.handle(Event::Saves(page.saves.request, SaveAction::Backup));
        let made = run.until("a backup by hand", |screen| screen.saves.rows.len() == 2);
        assert_eq!(made.no_backup, None);
        assert_eq!(made.stage, ended.stage);
    }
}

/// The game's folder of the stand-in, with progress in it.
fn with_progress(home: &Home) -> std::path::PathBuf {
    keep(home, &picked(home));
    let folder = home.folders().data.join("game/data/00000000/saves");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("slot"), b"old").unwrap();
    folder
}

/// Makes a save-store with one backup of the saves `with_progress` wrote.
fn with_backup(home: &Home) {
    let mut state = State::open(home.folders()).unwrap();
    let store = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    store
        .backup(&sixstar::engine::saves::Build::official("v1"), Kind::Manual)
        .unwrap();
}

fn shown(home: &Home, path: &std::path::Path) -> String {
    format!("~/{}", path.strip_prefix(&home.root).unwrap().display())
}

fn gone_folder(home: &Home, folder: &std::path::Path) -> String {
    format!(
        "The game folder isn't there: {}. Connect its drive or choose it again.",
        shown(home, folder)
    )
}

fn gone_exe(home: &Home, exe: &std::path::Path) -> String {
    format!(
        "The game exe isn't there: {}. Connect its drive or choose it again.",
        shown(home, exe)
    )
}

/// G-1: a played home names the folder when it is gone and is ready again with its saves' list
/// once the folder returns while the window stands idle. The window looks every two seconds, which
/// this and the tests below wait for.
#[test]
fn a_played_home_names_a_gone_game_folder_and_is_ready_when_it_returns() {
    let home = Home::new("gone-folder-played");
    keep(&home, &picked(&home));
    with_progress(&home);
    with_backup(&home);
    let folder = home.settings().game_folder.unwrap();
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    assert_eq!(ready(&mut run).stage, Stage::Ready);
    drop(run);
    let aside = home.root.join("aside");
    fs::rename(&folder, &aside).unwrap();
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let expected = gone_folder(&home, &folder);
    run.until("the folder's line", |screen| {
        screen.stage == Stage::Blocked(expected.clone())
    });
    fs::rename(&aside, &folder).unwrap();
    let start = Instant::now();
    let back = run.until("ready with the saves' list", |screen| {
        screen.stage == Stage::Ready
            && screen.saves.state == SaveState::Ready
            && !screen.saves.rows.is_empty()
    });
    assert!(
        start.elapsed() <= Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(back.saves.rows.len(), 1);
}

/// G-2: with only the exe gone the line names the exe.
#[test]
fn a_played_home_names_a_gone_exe() {
    let home = Home::new("gone-exe-played");
    keep(&home, &picked(&home));
    with_progress(&home);
    with_backup(&home);
    let settings = home.settings();
    let folder = settings.game_folder.unwrap();
    let exe = settings.game_exe.unwrap();
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    assert_eq!(ready(&mut run).stage, Stage::Ready);
    drop(run);
    let aside = folder.join("game.aside");
    fs::rename(&exe, &aside).unwrap();
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let expected = gone_exe(&home, &exe);
    run.until("the exe's line", |screen| {
        screen.stage == Stage::Blocked(expected.clone())
    });
    fs::rename(&aside, &exe).unwrap();
    let start = Instant::now();
    let back = run.until("ready with the exe back", |screen| {
        screen.stage == Stage::Ready && screen.saves.state == SaveState::Ready
    });
    assert!(
        start.elapsed() <= Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(back.saves.rows.len(), 1);
}

/// G-3: the folder renamed while the window is open and ready says so within 5 seconds, and the
/// settings keep both paths.
#[test]
fn a_folder_renamed_while_the_window_is_ready_says_so_without_changing_the_paths() {
    let home = Home::new("gone-folder-open");
    keep(&home, &picked(&home));
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    let before = home.settings();
    let folder = before.game_folder.clone().unwrap();
    let aside = home.root.join("aside");
    let expected = gone_folder(&home, &folder);
    let start = Instant::now();
    fs::rename(&folder, &aside).unwrap();
    run.until("the folder's line", |screen| {
        screen.stage == Stage::Blocked(expected.clone())
    });
    assert!(
        start.elapsed() <= Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    let after = home.settings();
    assert_eq!(after.game_folder, before.game_folder);
    assert_eq!(after.game_exe, before.game_exe);
    fs::rename(&aside, &folder).unwrap();
}

#[derive(Default)]
struct LookGate {
    calls: usize,
    first_go: bool,
    rest_go: bool,
}

struct Gate {
    state: std::sync::Mutex<LookGate>,
    cv: std::sync::Condvar,
}

impl Gate {
    fn wait_until(&self, what: &str, wanted: impl Fn(&LookGate) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut state = self.state.lock().unwrap();
        while !wanted(&state) {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "{what}: {} calls", state.calls);
            let (guard, _) = self.cv.wait_timeout(state, left).unwrap();
            state = guard;
        }
    }
}

/// G-4: a look that never answers holds neither pages nor closing, no second look starts while it
/// waits, and another folder picked meanwhile shows no line about the first one.
#[test]
fn a_look_that_waits_holds_nothing_and_a_new_folder_hides_the_old_answers() {
    let home = Home::new("look-that-waits");
    let settings = picked(&home);
    keep(&home, &settings);
    let first = settings.game_folder.unwrap();
    let gate = Arc::new(Gate {
        state: std::sync::Mutex::new(LookGate::default()),
        cv: std::sync::Condvar::new(),
    });
    let look: Arc<Look> = {
        let gate = Arc::clone(&gate);
        Arc::new(move |folder, exe| {
            let mut state = gate.state.lock().unwrap();
            state.calls += 1;
            let call = state.calls;
            gate.cv.notify_all();
            if call == 1 {
                while !state.first_go {
                    state = gate.cv.wait(state).unwrap();
                }
                return Some(Gone::Folder(folder.to_owned()));
            }
            if call == 2 {
                return Some(Gone::Exe(exe.to_owned()));
            }
            while !state.rest_go {
                state = gate.cv.wait(state).unwrap();
            }
            None
        })
    };
    let mut setup = parts();
    setup.look = look;
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    gate.wait_until("the first look", |state| state.calls >= 1);
    run.handle(Event::OpenSaves);
    run.until("the Saves page", |screen| screen.page == Page::Saves);
    run.handle(Event::Back);
    run.until("the Main page", |screen| screen.page == Page::Main);
    let calm = Instant::now() + Duration::from_millis(2400);
    {
        let mut state = gate.state.lock().unwrap();
        while state.calls == 1 && Instant::now() < calm {
            let left = calm.saturating_duration_since(Instant::now());
            let (guard, _) = gate.cv.wait_timeout(state, left).unwrap();
            state = guard;
        }
    }
    assert_eq!(
        gate.state.lock().unwrap().calls,
        1,
        "a second look started while the first waited"
    );
    let other = home.root.join("second-game");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("MicrosoftGame.Config"), crate::CONFIG).unwrap();
    let other_exe = other.join("game.exe");
    fs::write(&other_exe, crate::EXE).unwrap();
    run.handle(Event::Typed(Which::Folder, other.clone()));
    run.until("the second folder", |screen| {
        screen.folder.path() == Some(other.as_path())
            && screen.exe.path() == Some(other_exe.as_path())
    });
    {
        let mut state = gate.state.lock().unwrap();
        state.first_go = true;
        gate.cv.notify_all();
    }
    gate.wait_until("the look for the second folder", |state| state.calls >= 2);
    let expected = gone_exe(&home, &other_exe);
    run.until("the second folder's line", |screen| {
        let first_shown = shown(&home, &first);
        assert!(
            !matches!(&screen.stage, Stage::Blocked(why) if why.contains(&first_shown)),
            "a line about the first folder: {:?}",
            screen.stage
        );
        screen.stage == Stage::Blocked(expected.clone())
    });
    run.launcher.came_to_front();
    gate.wait_until("the look on focus", |state| state.calls >= 3);
    let (closed, elapsed) = std::sync::mpsc::channel();
    let closer = std::thread::spawn(move || {
        let start = Instant::now();
        drop(run);
        let _ = closed.send(start.elapsed());
    });
    let took = elapsed
        .recv_timeout(Duration::from_secs(5))
        .expect("closing waited for the look");
    closer.join().unwrap();
    assert!(
        took <= Duration::from_secs(5),
        "closing waited for the look: {took:?}"
    );
    let mut state = gate.state.lock().unwrap();
    state.rest_go = true;
    gate.cv.notify_all();
}

/// Large sparse files in the live saves, which another program can change while they are read.
fn big_saves(home: &Home, count: usize) -> Vec<std::path::PathBuf> {
    let folder = home.folders().data.join("game/data/00000000/saves");
    (0..count)
        .map(|index| {
            let path = folder.join(format!("big-{index}"));
            fs::File::create(&path).unwrap().set_len(4 << 20).unwrap();
            path
        })
        .collect()
}

/// Changes the sizes of `files` in place until `stop` is set, and leaves them at 4 MiB after.
fn churning(
    files: Vec<std::path::PathBuf>,
) -> (
    Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<()>,
) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let thread = std::thread::spawn(move || {
        let handles: Vec<_> = files
            .iter()
            .map(|path| fs::OpenOptions::new().write(true).open(path).unwrap())
            .collect();
        let mut flip = false;
        while !flag.load(Ordering::Relaxed) {
            flip = !flip;
            let size = if flip { 4 << 20 } else { (4 << 20) + 4096 };
            for handle in &handles {
                handle.set_len(size).unwrap();
            }
        }
        for handle in &handles {
            handle.set_len(4 << 20).unwrap();
        }
    });
    (stop, thread)
}

/// G-8: a look nobody asked for that meets another program changing the saves keeps Play usable
/// and is made again without a press, and the Saves page shows its list once changing ends.
#[test]
fn a_look_changed_by_another_program_leaves_play_usable_and_is_made_again() {
    use std::sync::atomic::Ordering;

    let home = Home::new("look-saves-changing");
    keep(&home, &picked(&home));
    with_progress(&home);
    with_backup(&home);
    let files = big_saves(&home, 10);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    run.until("the saves page", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    let (stop, writer) = churning(files);
    run.launcher.came_to_front();
    let failed = run.until("the look failed while changing", |screen| {
        screen.saves.state == SaveState::Failed
            && screen.saves.notice.as_deref()
                == Some("Another program is changing your saves. Wait a moment.")
    });
    assert_eq!(failed.stage, Stage::Ready);
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();
    let start = Instant::now();
    let ready = run.until("the list after the changing", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && !screen.saves.rows.is_empty()
    });
    assert!(
        start.elapsed() <= Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(ready.saves.rows.len(), 1);
}

/// G-8: a restore that fails while another program changes the saves keeps its sentence through
/// the looks that follow.
#[test]
fn a_restore_that_fails_while_the_saves_change_keeps_its_sentence() {
    use std::sync::atomic::Ordering;

    let home = Home::new("restore-saves-changing");
    keep(&home, &picked(&home));
    with_progress(&home);
    with_backup(&home);
    let files = big_saves(&home, 10);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("the saves page", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    let backup = page.saves.rows[0].id.clone();
    let (stop, writer) = churning(files);
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Restore(backup),
    ));
    let failed = run.until("the restore failed", |screen| {
        screen.saves.state == SaveState::Failed
            && screen.saves.notice.as_deref() == Some("The saves changed. Choose the backup again.")
    });
    assert_eq!(
        failed.saves.notice.as_deref(),
        Some("The saves changed. Choose the backup again.")
    );
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();
    let start = Instant::now();
    let ready = run.until("the list after the changing", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && !screen.saves.rows.is_empty()
    });
    assert!(
        start.elapsed() <= Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(
        ready.saves.notice.as_deref(),
        Some("The saves changed. Choose the backup again.")
    );
}

/// A press before the window's first look has answered still names a gone folder, from the
/// start's own look on its thread, and starts nothing.
#[test]
fn a_press_before_the_first_look_answer_names_a_gone_folder() {
    let home = Home::new("press-before-look");
    let settings = picked(&home);
    keep(&home, &settings);
    let folder = settings.game_folder.unwrap();
    say(&home, "stand-in.sh", "touch started");
    let gate = Arc::new(Gate {
        state: std::sync::Mutex::new(LookGate::default()),
        cv: std::sync::Condvar::new(),
    });
    let look: Arc<Look> = {
        let gate = Arc::clone(&gate);
        Arc::new(move |_, _| {
            let mut state = gate.state.lock().unwrap();
            state.calls += 1;
            gate.cv.notify_all();
            while !state.rest_go {
                state = gate.cv.wait(state).unwrap();
            }
            None
        })
    };
    let mut setup = parts();
    setup.look = look;
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    gate.wait_until("the first look", |state| state.calls >= 1);
    let aside = home.root.join("aside");
    fs::rename(&folder, &aside).unwrap();
    run.handle(Event::Play);
    let expected = gone_folder(&home, &folder);
    let shown = run.until("the start's own look", |screen| {
        matches!(&screen.stage, Stage::Failed(why) | Stage::Blocked(why) if why == &expected)
    });
    assert_eq!(shown.stage, Stage::Failed(expected));
    assert!(!home.folders().data.join("game/started").exists());
    {
        let mut state = gate.state.lock().unwrap();
        state.rest_go = true;
        gate.cv.notify_all();
    }
    fs::rename(&aside, &folder).unwrap();
}

fn look_gate() -> Arc<Gate> {
    Arc::new(Gate {
        state: std::sync::Mutex::new(LookGate::default()),
        cv: std::sync::Condvar::new(),
    })
}

/// A look that waits at every call until the gate is released, and then finds neither path gone.
fn gated_look(gate: &Arc<Gate>) -> Arc<Look> {
    let gate = Arc::clone(gate);
    Arc::new(move |_, _| {
        let mut state = gate.state.lock().unwrap();
        state.calls += 1;
        gate.cv.notify_all();
        while !state.rest_go {
            state = gate.cv.wait(state).unwrap();
        }
        None
    })
}

fn release_look(gate: &Gate) {
    let mut state = gate.state.lock().unwrap();
    state.rest_go = true;
    gate.cv.notify_all();
}

/// A press that found the game exe gone stops saying so once the look finds it back, with no
/// input.
#[test]
fn a_failed_press_for_a_gone_exe_stops_saying_so_when_the_look_finds_it_back() {
    let home = Home::new("press-gone-exe-back");
    let settings = picked(&home);
    keep(&home, &settings);
    with_progress(&home);
    with_backup(&home);
    let exe = settings.game_exe.unwrap();
    let aside = home.root.join("game-aside");
    say(&home, "stand-in.sh", "touch started");
    let gate = look_gate();
    let mut setup = parts();
    setup.look = gated_look(&gate);
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    gate.wait_until("the first look", |state| state.calls >= 1);
    run.until("ready to play", |screen| {
        screen.stage == Stage::Ready && screen.saves.state == SaveState::Ready
    });
    fs::rename(&exe, &aside).unwrap();
    run.handle(Event::Play);
    let expected = gone_exe(&home, &exe);
    let failed = run.until("the start's own look", |screen| {
        screen.stage == Stage::Failed(expected.clone())
    });
    assert_eq!(failed.stage, Stage::Failed(expected.clone()));
    fs::rename(&aside, &exe).unwrap();
    release_look(&gate);
    let start = Instant::now();
    run.until("the exe's sentence gone", |screen| {
        screen.stage == Stage::Ready
    });
    assert!(
        start.elapsed() <= Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

/// A saves refusal made while the game folder was gone goes once the look finds the folder back,
/// even when no look saw it gone.
#[test]
fn a_saves_refusal_from_a_gone_folder_goes_when_the_look_finds_it_back() {
    let home = Home::new("saves-refused-gone-folder");
    keep(&home, &picked(&home));
    with_progress(&home);
    with_backup(&home);
    let folder = home.settings().game_folder.unwrap();
    let aside = home.root.join("aside");
    fs::rename(&folder, &aside).unwrap();
    let gate = look_gate();
    let mut setup = parts();
    setup.look = gated_look(&gate);
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    gate.wait_until("the first look", |state| state.calls >= 1);
    run.until("the saves refused for the gone folder", |screen| {
        screen.saves.state == SaveState::Failed
            && screen.stage
                == Stage::Blocked("The game's config can't be read to find the saves.".to_owned())
    });
    fs::rename(&aside, &folder).unwrap();
    release_look(&gate);
    let start = Instant::now();
    let back = run.until("ready with the saves' list", |screen| {
        screen.stage == Stage::Ready
            && screen.saves.state == SaveState::Ready
            && !screen.saves.rows.is_empty()
    });
    assert!(
        start.elapsed() <= Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(back.saves.rows.len(), 1);
}

/// A Play that could not open the saves leaves the Saves page looking again rather than ready, so
/// the next action works once the config is back.
#[test]
fn a_play_that_could_not_open_the_saves_leaves_the_saves_page_looking_again() {
    let home = Home::new("play-saves-not-open");
    keep(&home, &picked(&home));
    with_progress(&home);
    with_backup(&home);
    let config = home
        .settings()
        .game_folder
        .unwrap()
        .join("MicrosoftGame.Config");
    let gate = look_gate();
    let mut setup = parts();
    setup.look = gated_look(&gate);
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    gate.wait_until("the first look", |state| state.calls >= 1);
    run.handle(Event::OpenSaves);
    run.until("the Saves page ready", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    let kept = fs::read(&config).unwrap();
    fs::remove_file(&config).unwrap();
    run.handle(Event::Play);
    let failed = run.until("the page saying the config can't be read", |screen| {
        screen.saves.state == SaveState::Failed
            && screen.saves.notice.as_deref()
                == Some("The game's config can't be read to find the saves.")
    });
    assert_eq!(
        failed.saves.notice.as_deref(),
        Some("The game's config can't be read to find the saves.")
    );
    fs::write(&config, kept).unwrap();
    run.launcher.came_to_front();
    let ready = run.until("the page ready again", |screen| {
        screen.saves.state == SaveState::Ready && !screen.saves.rows.is_empty()
    });
    run.handle(Event::Saves(ready.saves.request, SaveAction::Backup));
    let made = run.until("a backup by hand", |screen| screen.saves.rows.len() == 2);
    assert_eq!(made.saves.rows.len(), 2);
    release_look(&gate);
}

/// G-10: a game folder without the right to read it is not gone. It takes the two seconds until the
/// second look.
#[test]
fn an_unreadable_game_folder_keeps_todays_sentence() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new("game-folder-no-read");
    keep(&home, &picked(&home));
    with_progress(&home);
    with_backup(&home);
    let folder = home.settings().game_folder.unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();
    let (told, looks) = std::sync::mpsc::channel();
    let mut setup = parts();
    setup.look = Arc::new(move |folder, exe| {
        let gone = Gone::look(folder, exe);
        drop(told.send(gone.clone()));
        gone
    });
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    // The second look starts once the first one's answer is taken.
    for _ in 0..2 {
        let gone = looks.recv_timeout(Duration::from_secs(15)).expect("a look");
        assert_eq!(gone, None);
        run.launcher.came_to_front();
    }
    run.handle(Event::OpenSaves);
    run.until("the Saves page", |screen| screen.page == Page::Saves);
    run.handle(Event::Back);
    let shown = run.until("why Play is off", |screen| {
        screen.page == Page::Main && matches!(screen.stage, Stage::Blocked(_))
    });
    let sentence = "The game's config can't be read to find the saves.".to_owned();
    assert_eq!(shown.stage, Stage::Blocked(sentence));
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A person whose save is there is not told to save in the game first.
#[test]
fn the_page_knows_a_save_without_a_backup_from_no_save_at_all() {
    for saved in [false, true] {
        let home = Home::new("saves-first-backup");
        if saved {
            with_progress(&home);
        } else {
            keep(&home, &picked(&home));
        }
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        run.handle(Event::OpenSaves);
        let page = run.until("the page", |screen| {
            screen.page == Page::Saves && screen.saves.state == SaveState::Ready
        });
        assert_eq!(page.saves.rows, []);
        assert_eq!(page.saves.progress, saved);
    }
}

/// Presses Play until the saves refuse it, and waits until the window has found the same.
fn refused(run: &mut Run, sentence: &str) {
    run.handle(Event::Play);
    run.until(
        sentence,
        |s| matches!(&s.stage, Stage::Failed(why) | Stage::Blocked(why) if why == sentence),
    );
    run.until("the look at the saves", |s| {
        s.stage == Stage::Blocked(sentence.to_owned())
    });
}

/// What a link or a lock in the saves made Play say goes with it, without another Play.
#[test]
fn a_refusal_for_the_save_folder_goes_once_the_folder_is_mended() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;

    type Act = fn(&Path);
    let lock: Act = |folder| fs::set_permissions(folder, PermissionsExt::from_mode(0o0)).unwrap();
    let link: Act = |folder| symlink("/nowhere", folder.join("link")).unwrap();
    let unlink: Act = |folder| fs::remove_file(folder.join("link")).unwrap();
    let unlock: Act =
        |folder| fs::set_permissions(folder, PermissionsExt::from_mode(0o700)).unwrap();
    for (sentence, damage, mend) in [
        (
            "Couldn't access the save files. Check the folder permissions.",
            lock,
            unlock,
        ),
        (
            "Remove links and special files from the save folder first.",
            link,
            unlink,
        ),
    ] {
        let home = Home::new("saves-mended");
        let folder = with_progress(&home);
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        damage(&folder);
        refused(&mut run, sentence);
        // Looked at again while nothing has changed, it stays.
        run.launcher.came_to_front();
        let again = run.during(std::time::Duration::from_millis(500));
        let last = again.last().expect("the window looked again");
        assert_eq!(last.stage, Stage::Blocked(sentence.to_owned()));
        mend(&folder);
        run.launcher.came_to_front();
        ready(&mut run);
    }
}

/// Play refused for separate saves that are gone says so until they are back, or until shared ones
/// are chosen.
#[test]
fn a_refusal_for_missing_separate_saves_goes_with_either_way_out() {
    const MISSING: &str =
        "Separate saves are missing. Open Saves to restore a backup or use shared saves.";
    for shared in [false, true] {
        let home = Home::new("saves-separate");
        with_progress(&home);
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        run.handle(Event::OpenSaves);
        let on_saves = |run: &mut Run, state: SaveState| {
            run.until("Saves", |s| {
                s.page == sixstar::ui::Page::Saves && s.saves.state == state
            })
        };
        let page = on_saves(&mut run, SaveState::Ready);
        run.handle(Event::Saves(page.saves.request, SaveAction::Private(true)));
        run.until("separate saves", |s| {
            s.saves.private && s.saves.state == SaveState::Ready
        });
        run.handle(Event::Back);
        run.until("Play", |s| s.page == sixstar::ui::Page::Main);
        let store = home.folders().data.join("save-store/00000000");
        let (sets, aside) = (store.join("sets"), home.root.join("aside"));
        fs::rename(&sets, &aside).unwrap();
        refused(&mut run, MISSING);
        if shared {
            run.handle(Event::OpenSaves);
            let page = on_saves(&mut run, SaveState::Missing);
            run.handle(Event::Saves(page.saves.request, SaveAction::Private(false)));
        } else {
            fs::rename(&aside, &sets).unwrap();
            run.launcher.came_to_front();
        }
        ready(&mut run);
    }
}

/// What the window cannot see mended stays, however often it looks: the network is asked only by
/// the next Play.
#[test]
fn a_refusal_for_the_network_stays_when_the_window_looks_again() {
    let home = Home::new("saves-offline");
    with_progress(&home);
    say(&home, "setup.txt", "offline");
    let check = FakeCheck::default();
    let mut run = Run::start_with(&home, &check, parts());
    ready(&mut run);
    run.handle(Event::Play);
    let failed = run.until("offline", |s| matches!(s.stage, Stage::Failed(_)));
    let asked = check.asked().len();
    run.launcher.came_to_front();
    check.wait_asked(asked + 1);
    run.handle(Event::OpenSaves);
    run.until("Saves", |s| {
        s.page == sixstar::ui::Page::Saves && s.saves.state == SaveState::Ready
    });
    run.handle(Event::Back);
    let back = run.until("Play", |s| s.page == sixstar::ui::Page::Main);
    assert_eq!(back.stage, failed.stage);
}

/// A game that ran already when Play was pressed takes the sentence about it along.
#[test]
fn a_refusal_for_a_running_game_goes_with_that_game() {
    let home = Home::new("saves-running");
    with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.folders().data.join("game.lock"))
        .unwrap();
    lock.lock().unwrap();
    run.handle(Event::Play);
    let failed = run.until("refused", |s| matches!(s.stage, Stage::Failed(_)));
    assert_eq!(failed.stage, Stage::Failed(super::R15.to_owned()));
    drop(lock);
    run.launcher.came_to_front();
    ready(&mut run);
}

#[test]
fn a_failed_version_copy_stops_play_and_a_damaged_backup_does_not() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new("save-version");
    let mut settings = picked(&home);
    settings.automatic_backups = false;
    keep(&home, &settings);
    let data = home.folders().data;
    let slot = data.join("game/data/00000000/saves/slot");
    fs::create_dir_all(slot.parent().unwrap()).unwrap();
    fs::write(&slot, b"before").unwrap();
    let mut state = State::open(home.folders()).unwrap();
    let store = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    let old = sixstar::engine::saves::Build::official("v0");
    let mut prior = Vec::new();
    for _ in 0..5 {
        prior.insert(0, store.backup(&old, Kind::Manual).unwrap().unwrap());
    }
    let damaged = prior[4].contents().join("saves/slot");
    fs::write(&damaged, b"broken").unwrap();
    drop((store, state));
    // The copy can be written and not put among the backups.
    let backups = data.join("save-store/00000000/backups");
    let allow = |mode| fs::set_permissions(&backups, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o500);
    say(
        &home,
        "stand-in.sh",
        "printf after > data/00000000/saves/slot; echo '[larp exited with code 0]'",
    );
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let initial = ready(&mut run);
    assert_eq!(initial.saves.rows.len(), 5);
    assert!(!initial.saves.automatic);
    run.handle(Event::Play);
    let failed = run.until("version refused", |s| matches!(s.stage, Stage::Failed(_)));
    let shown = backups
        .strip_prefix(&home.root)
        .expect("the data folder is inside the test's home");
    assert_eq!(
        failed.stage,
        Stage::Failed(format!(
            "Couldn't write the backup to ~/{}. Check the folder permissions.",
            shown.display()
        ))
    );
    assert!(home.root.join("prepared").is_file());
    assert_eq!(failed.saves.rows, initial.saves.rows);
    assert_eq!(fs::read(&damaged).unwrap(), b"broken");
    assert_eq!(fs::read(&slot).unwrap(), b"before");
    assert!(!data.join("game/sixstar-start.cmd").try_exists().unwrap());
    assert!(
        !data
            .join("save-store/00000000/played")
            .try_exists()
            .unwrap()
    );
    allow(0o700);
    run.saves_read();
    run.handle(Event::Play);
    run.until("version started", |s| s.stage == Stage::Closed);
    drop(run);
    assert_eq!(fs::read(slot).unwrap(), b"after");
    let mut state = State::open(home.folders()).unwrap();
    let rows = Saves::open(state.judge().unwrap(), state.settings())
        .unwrap()
        .list()
        .unwrap();
    assert_eq!(rows[1..], prior[..4]);
    assert_eq!(rows[0].kind, Kind::BeforeVersion);
    assert_ne!(rows[0].build, old);
    assert_eq!(
        fs::read(rows[0].contents().join("saves/slot")).unwrap(),
        b"before"
    );
    let name = damaged.strip_prefix(&backups).unwrap();
    let aside = backups.with_file_name("set-aside").join(name);
    assert_eq!(fs::read(aside).unwrap(), b"broken");
}

/// G-7: another program changing the saves while the copy before a start reads them refuses the
/// start with its own sentence, leaves the other program's saves in place, and lets Play start
/// the game next time.
#[cfg(unix)]
#[test]
fn a_save_changed_during_the_copy_before_a_start_is_named_and_the_next_press_starts() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let big = 4_usize << 20;
    for replaced in [false, true] {
        let home = Home::new("saves-changing-start");
        keep(&home, &picked(&home));
        let data = home.folders().data;
        let slot = data.join("game/data/00000000/saves/slot");
        fs::create_dir_all(slot.parent().unwrap()).unwrap();
        fs::write(&slot, vec![0_u8; big]).unwrap();
        say(
            &home,
            "stand-in.sh",
            "touch started; echo '[larp exited with code 0]'",
        );
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        let copy = data.join("save-store/00000000/writing/files/saves/slot");
        let written = Arc::new(AtomicBool::new(false));
        let wrote = Arc::clone(&written);
        let live = slot.clone();
        let writer = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !copy.exists() {
                if Instant::now() >= deadline {
                    return;
                }
                std::hint::spin_loop();
            }
            let bytes = vec![7_u8; big + 100];
            if replaced {
                let aside = live.with_extension("aside");
                fs::write(&aside, &bytes).unwrap();
                fs::rename(&aside, &live).unwrap();
            } else {
                fs::write(&live, &bytes).unwrap();
            }
            wrote.store(true, Ordering::Relaxed);
        });
        run.handle(Event::Play);
        let failed = run.until("the start refused", |s| matches!(s.stage, Stage::Failed(_)));
        writer.join().unwrap();
        assert!(
            written.load(Ordering::Relaxed),
            "{replaced}: the writer missed"
        );
        assert_eq!(
            failed.stage,
            Stage::Failed(
                "Another program is changing your saves. Wait a moment, then press Play again."
                    .to_owned()
            )
        );
        assert_eq!(fs::read(&slot).unwrap(), vec![7_u8; big + 100]);
        run.handle(Event::Play);
        let started = run.until("the game runs", |s| s.stage == Stage::Closed);
        assert_eq!(started.stage, Stage::Closed);
        assert!(data.join("game/started").is_file());
    }
}

#[test]
fn changing_the_title_during_window_preparation_requires_a_fresh_play() {
    let home = Home::new("save-title-start");
    let settings = picked(&home);
    keep(&home, &settings);
    let folder = settings.game_folder.unwrap();
    let data = home.folders().data;
    for (title, value) in [("00000000", "first"), ("0000002A", "second")] {
        let saves = data.join("game/data").join(title).join("saves");
        fs::create_dir_all(&saves).unwrap();
        fs::write(saves.join("slot"), value).unwrap();
    }
    say(
        &home,
        "stand-in.sh",
        "touch started; printf played > data/0000002A/saves/slot; echo '[larp exited with code 0]'",
    );
    let mut setup = parts();
    setup.prepare = |data, files, host, cancel, report| {
        let ready = super::prepared(data, files, host, cancel, report)?;
        let config = host
            .person_home
            .join("around/games/my-game")
            .join(sixstar::engine::find::CONFIG_FILE);
        let text = fs::read_to_string(&config).unwrap();
        if !text.contains("<TitleId>") {
            fs::write(
                config,
                text.replace("</Game>", "<TitleId>2a</TitleId></Game>"),
            )
            .unwrap();
        }
        Ok(ready)
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let first = run.until("first inventory", |screen| {
        screen.saves.state == SaveState::Ready && screen.page == sixstar::ui::Page::Saves
    });
    run.handle(Event::Back);
    run.handle(Event::Play);
    run.until("preparing", |screen| {
        matches!(screen.stage, Stage::Getting(_))
    });
    run.handle(Event::OpenSaves);
    let fresh = run.until("changed title after preparation", |screen| {
        screen.saves.request != first.saves.request
            && screen.saves.state == SaveState::Ready
            && screen.page == sixstar::ui::Page::Saves
    });
    assert_eq!(sixstar::engine::find::title_id(&folder).unwrap(), 42);
    assert_eq!(fresh.saves.rows, []);
    assert_eq!(fresh.saves.notice, None);
    assert_eq!(fresh.stage, Stage::Ready);
    assert!(!data.join("game/started").try_exists().unwrap());
    assert!(!data.join("save-store").try_exists().unwrap());
    run.handle(Event::Back);
    run.handle(Event::Play);
    run.until("second title protected", |screen| {
        screen.stage == Stage::Closed && screen.saves.rows.len() == 2
    });
    drop(run);
    assert!(data.join("game/started").is_file());
    assert!(!data.join("save-store/00000000").try_exists().unwrap());
    let mut state = State::open(home.folders()).unwrap();
    let saves = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    let rows = saves.list().unwrap();
    assert_eq!(
        rows.iter().map(|row| row.kind).collect::<Vec<_>>(),
        [Kind::AfterGame, Kind::BeforeVersion]
    );
    for (row, bytes) in rows.iter().zip(["played", "second"]) {
        assert_eq!(
            fs::read(row.contents().join("saves/slot")).unwrap(),
            bytes.as_bytes()
        );
    }
}

#[test]
fn an_in_place_title_change_keeps_the_game_backup_but_not_its_notice() {
    for change in [false, true] {
        let home = Home::new("saves-title");
        let settings = picked(&home);
        let config = settings
            .game_folder
            .as_ref()
            .unwrap()
            .join(sixstar::engine::find::CONFIG_FILE);
        let original = fs::read_to_string(&config).unwrap();
        keep(&home, &settings);
        let data = home.folders().data;
        for (title, value) in [("00000000", "first"), ("0000002A", "second")] {
            let folder = data.join("game/data").join(title).join("saves");
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("slot"), value).unwrap();
        }
        say(&home, "stand-in.sh", "exec sleep 1000");
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        run.handle(Event::Play);
        let started = run.until("playing the first title", |s| {
            matches!(s.stage, Stage::Running(_))
        });
        fs::write(data.join("game/data/00000000/saves/slot"), b"end").unwrap();
        if change {
            fs::write(
                &config,
                original.replace("</Game>", "<TitleId>2a</TitleId></Game>"),
            )
            .unwrap();
        }
        run.handle(Event::Stop);
        run.handle(Event::OpenSaves);
        let current = run.until("inventory after Stop", |s| {
            s.page == sixstar::ui::Page::Saves
                && s.saves.request != started.saves.request
                && s.saves.state == SaveState::Ready
        });
        if change {
            assert_eq!(current.saves.notice, None);
            assert_eq!(current.saves.rows, []);
            assert_eq!(current.stage, Stage::Ready);
            run.handle(Event::Saves(started.saves.request, SaveAction::Backup));
            run.handle(Event::Saves(current.saves.request, SaveAction::Backup));
            let fresh = run.until("new title receipt", |s| s.saves.rows.len() == 1);
            assert_eq!(fresh.saves.rows[0].bytes, 6);
        } else {
            assert!(current.saves.notice.is_some());
            assert_eq!(current.stage, Stage::Stopped);
        }
        drop(run);
        fs::write(config, original).unwrap();
        let mut state = State::open(home.folders()).unwrap();
        let saves = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
        let receipts = saves
            .list()
            .unwrap()
            .into_iter()
            .map(|row| {
                let bytes = fs::read(row.contents().join("saves/slot")).unwrap();
                (row.kind, bytes)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            receipts,
            [
                (Kind::AfterGame, b"end".to_vec()),
                (Kind::BeforeVersion, b"first".to_vec()),
            ]
        );
    }
}

#[test]
fn a_swapped_data_folder_cannot_inherit_a_games_result_or_its_next_write() {
    let home = Home::new("save-drive-replaced");
    keep(&home, &picked(&home));
    let data = home.folders().data;
    let old = data.with_file_name("original");
    let slot = "game/data/00000000/saves/slot";
    fs::create_dir_all(data.join("game/data/00000000/saves")).unwrap();
    fs::write(data.join(slot), b"first").unwrap();
    say(&home, "stand-in.sh", "exec sleep 60");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::Play);
    let playing = run.until("playing", |s| matches!(s.stage, Stage::Running(_)));
    fs::rename(&data, &old).unwrap();
    fs::create_dir_all(data.join("game/data/00000000/saves")).unwrap();
    fs::write(data.join(slot), b"other").unwrap();
    run.handle(Event::Stop);
    run.handle(Event::OpenSaves);
    let failed = run.until("changed drive refused", |s| {
        s.page == sixstar::ui::Page::Saves && s.saves.state == SaveState::Failed
    });
    assert!(matches!(failed.stage, Stage::Blocked(_)));
    assert_eq!(failed.saves.rows, []);
    run.handle(Event::Saves(playing.saves.request, SaveAction::Backup));
    run.handle(Event::Play);
    drop(run);
    assert_eq!(fs::read(data.join(slot)).unwrap(), b"other");
    assert_eq!(fs::read(old.join(slot)).unwrap(), b"first");
    assert_eq!(fs::read_dir(&data).unwrap().count(), 1);
}

#[test]
fn stale_restore_does_not_follow_a_row_to_its_new_position() {
    let home = Home::new("saves-confirm");
    keep(&home, &picked(&home));
    let folder = home.folders().data.join("game/data/00000000/saves");
    fs::create_dir_all(&folder).unwrap();
    let slot = folder.join("slot");
    fs::write(&slot, b"one").unwrap();
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let initial = run.until("inventory", |screen| {
        screen.page == sixstar::ui::Page::Saves && screen.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(initial.saves.request, SaveAction::Backup));
    let first = run.until("first receipt", |screen| screen.saves.rows.len() == 1);
    let id = first.saves.rows[0].id.clone();
    fs::write(&slot, b"two").unwrap();
    run.handle(Event::Saves(first.saves.request, SaveAction::Backup));
    let second = run.until("second receipt", |screen| screen.saves.rows.len() == 2);
    // One form of time for every row: "Just now" or a single unit, never seconds or an exact time.
    let one_form = |ago: &str| {
        ago == "Just now" || {
            let words: Vec<&str> = ago.split(' ').collect();
            words.len() == 3
                && words[2] == "ago"
                && words[0].chars().all(|character| character.is_ascii_digit())
                && matches!(
                    words[1],
                    "minute" | "minutes" | "hour" | "hours" | "day" | "days"
                )
        }
    };
    for row in &second.saves.rows {
        assert!(one_form(&row.ago), "one form of time: {row:?}");
        assert_ne!(row.ago, row.date, "the exact time is the tip: {row:?}");
    }
    fs::write(&slot, b"three").unwrap();
    run.handle(Event::Saves(
        first.saves.request,
        SaveAction::Restore(id.clone()),
    ));
    run.handle(Event::Back);
    let untouched = run.until("through the stale request", |screen| {
        screen.page == sixstar::ui::Page::Main
    });
    assert_eq!(untouched.saves.rows, second.saves.rows);
    assert!(
        untouched.saves.notice.is_some(),
        "a stale restore says why it was refused"
    );
    assert_eq!(fs::read(&slot).unwrap(), b"three");
    run.handle(Event::OpenSaves);
    run.handle(Event::Saves(second.saves.request, SaveAction::Restore(id)));
    let done = run.until("safety receipt", |screen| screen.saves.rows.len() == 3);
    assert_eq!(done.saves.rows[0].bytes, 5);
    assert_eq!(fs::read(slot).unwrap(), b"one");
}

/// The page brings into view what it counts as an answer: each press gets one, whether it did
/// something or was refused, and a look at the saves nobody asked for gets none.
#[test]
fn each_press_on_saves_counts_one_answer_and_a_look_at_them_none() {
    let home = Home::new("saves-answers");
    with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let mut request = run
        .until("the page", |screen| {
            screen.page == sixstar::ui::Page::Saves && screen.saves.state == SaveState::Ready
        })
        .saves
        .request;
    for (answers, action, said) in [
        (1, SaveAction::Backup, Some("Saves backed up.")),
        (2, SaveAction::Backup, Some("Saves backed up.")),
        (3, SaveAction::Private(true), None),
        (
            4,
            SaveAction::Restore("no such backup".to_owned()),
            Some("The saves changed. Choose the backup again."),
        ),
    ] {
        run.handle(Event::Saves(request, action));
        let answered = run.until("the answer", |screen| {
            screen.saves.answers == answers && screen.saves.state == SaveState::Ready
        });
        assert_eq!(answered.saves.notice.as_deref(), said);
        request = answered.saves.request;
    }
    run.launcher.came_to_front();
    let looked = run.until("another look", |screen| {
        screen.saves.request > request && screen.saves.state == SaveState::Ready
    });
    assert_eq!(looked.saves.answers, 4);
}

/// A second window was refused beside the first one and opens once that is closed: the one switch
/// moved in it goes on top of what the first one saved, and it shows the rest as that left it.
#[test]
fn a_window_that_waited_for_another_one_changes_only_its_own_switch() {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use sixstar::ui::{Access, FolderBox, Page, Portal, Screen};

    use crate::chooser::{Answer, Bus, portal};

    const ALREADY_OPEN: &str = "Another SixStar window is already open.";

    let home = Home::new("saves-two-windows");
    let [two, three] = ["drive-two", "drive-three"].map(|name| home.root.join(name));
    for folder in [&two, &three] {
        fs::create_dir_all(folder).unwrap();
    }
    keep(&home, &picked(&home));
    let bus = Bus::start(&home.root);
    let _asked = portal(&bus, Answer::Chosen(format!("file://{}", two.display())));
    let window = || {
        let setup = super::Parts {
            portal: Portal::at(bus.address.clone()),
            ..parts()
        };
        Run::start_with(&home, &FakeCheck::default(), setup)
    };
    let is_settled =
        |screen: &Screen| screen.page == Page::Saves && screen.saves.state == SaveState::Ready;
    let is_on_two = |screen: &Screen| screen.more.folders.data_folder.as_ref() == Some(&two);

    let mut first = window();
    first.handle(Event::OpenSaves);
    let page = first.until("the first window's saves", is_settled);
    let mut second = window();
    let already_open = Stage::Blocked(ALREADY_OPEN.to_owned());
    second.until("refused", |screen| screen.stage == already_open);
    second.handle(Event::TypedFolder(FolderBox::Data, three));
    second.handle(Event::Allow(Access::Network, true));
    let waiting = second.until("its own switch", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    assert_eq!(waiting.stage, already_open);

    first.handle(Event::Allow(Access::Sound, true));
    let automatic = SaveAction::Automatic(false);
    first.handle(Event::Saves(page.saves.request, automatic));
    first.until("no more backups", |screen| !screen.saves.automatic);
    first.handle(Event::ChooseDataFolder);
    first.until("the second drive", |screen| {
        is_settled(screen) && is_on_two(screen)
    });
    drop(first);

    // A child process that another test starts holds a copy of the claims for a moment.
    for _ in 0..100 {
        second.launcher.came_to_front();
        let shown = second.during(Duration::from_millis(50));
        if shown.iter().any(is_on_two) {
            break;
        }
    }
    let shown = second.until("open on what the first one left", is_on_two);
    assert!(!shown.saves.automatic, "shown on, and no backup is made");
    assert_eq!(
        shown.allowed,
        BTreeSet::from([Access::Sound, Access::Controller, Access::Network])
    );
    let kept = home.settings();
    assert_eq!(kept.data_folder, Some(two));
    assert_eq!(
        (kept.automatic_backups, kept.sound, kept.network),
        (false, true, true)
    );
}

/// F3: after a restore the window looks at larp's files again, so the question about the backup's
/// other settings stands before Play starts with them.
#[test]
fn a_restore_looks_at_larps_files_again_before_play() {
    let home = Home::new("saves-restore-look");
    let mut settings = picked(&home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(&home, &settings);
    let slot = home.folders().data.join("game/data/00000000/saves/slot");
    fs::create_dir_all(slot.parent().expect("the saves folder")).expect("make the saves folder");
    fs::write(&slot, b"old").expect("write progress");
    say(
        &home,
        "stand-in.sh",
        &format!("printf new > '{}'\nexit 0", slot.display()),
    );
    let mut run = Run::start_with(&home, &FakeCheck::four_k(Maker::Amd, 24 << 10), parts());
    ready(&mut run);
    run.saves_read();
    run.handle(Event::Play);
    let first = run.until("the first game ended", |screen| {
        matches!(screen.stage, Stage::Closed | Stage::Stopped) && !screen.saves.rows.is_empty()
    });
    let id = first.saves.rows[0].id.clone();
    run.handle(Event::PickProfile(3));
    run.until("High chosen", |screen| screen.picture.chosen == 3);
    run.saves_read();
    run.handle(Event::Play);
    run.until("the next game begins", |screen| {
        matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
    });
    run.until("the High game ended", |screen| {
        matches!(screen.stage, Stage::Closed | Stage::Stopped)
    });
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(page.saves.request, SaveAction::Restore(id)));
    run.until("restored", |screen| {
        screen.saves.state == SaveState::Ready
            && screen.saves.notice.as_deref() == Some("Saves restored.")
    });
    let shown = run.until("the question after the restore", |screen| {
        screen.changes.showing
            && screen.changes.rows.iter().any(|row| {
                row.label == "Upscaler mode" && row.sixstar == "quality" && row.game == "balanced"
            })
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Frame-rate cap" && row.sixstar == "60" && row.game == "30")
    });
    assert!(shown.changes.rows.len() >= 2, "{:?}", shown.changes.rows);
}

/// F3: a plain backup is no reason to ask a question the person closed with Escape again.
#[test]
fn a_backup_does_not_bring_back_a_dismissed_question() {
    let home = Home::new("saves-backup-dismissed");
    let settings = picked(&home);
    keep(&home, &settings);
    let title = home.folders().data.join("game/data/00000000");
    let slot = title.join("saves/slot");
    fs::create_dir_all(slot.parent().expect("the saves folder")).expect("make the saves folder");
    fs::write(&slot, b"old").expect("write progress");
    fs::write(title.join("settings.ini"), "gamma = 12\n").expect("write the game's change");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    run.until("the question", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "12")
    });
    run.handle(Event::DismissChanges);
    run.until("dismissed", |screen| !screen.changes.showing);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(page.saves.request, SaveAction::Backup));
    run.until("the backup", |screen| screen.saves.rows.len() == 1);
    run.handle(Event::Back);
    run.until("Play", |screen| screen.page == Page::Main);
    let screens = run.during(std::time::Duration::from_millis(400));
    assert!(
        screens
            .iter()
            .all(|screen| !screen.changes.showing && screen.changes.rows.is_empty()),
        "a plain backup asked the dismissed question again: {screens:?}"
    );
}

/// F3: a switch between shared and own saves looks at larp's files again, also back on a set
/// whose question was closed with Escape before.
#[test]
fn a_save_set_switch_looks_at_larps_files_again() {
    let home = Home::new("saves-switch-look");
    let mut settings = picked(&home);
    settings.profile = Profile::named("balanced".to_owned());
    keep(&home, &settings);
    let title = home.folders().data.join("game/data/00000000");
    let slot = title.join("saves/slot");
    fs::create_dir_all(slot.parent().expect("the saves folder")).expect("make the saves folder");
    fs::write(&slot, b"old").expect("write progress");
    fs::write(title.join("settings.ini"), "gamma = 12\n").expect("write the game's change");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    run.until("the question", |screen| {
        screen.changes.showing
            && screen
                .changes
                .rows
                .iter()
                .any(|row| row.label == "Gamma" && row.game == "12")
    });
    run.handle(Event::DismissChanges);
    run.until("dismissed", |screen| !screen.changes.showing);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(page.saves.request, SaveAction::Private(true)));
    let separate = run.until("the question on the separate set", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.private
            && screen.changes.showing
            && screen.changes.rows.iter().any(|row| row.label == "Gamma")
    });
    run.handle(Event::Saves(
        separate.saves.request,
        SaveAction::Private(false),
    ));
    run.until("the question on shared again", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && !screen.saves.private
            && screen.changes.showing
            && screen.changes.rows.iter().any(|row| row.label == "Gamma")
    });
}

#[test]
fn private_choice_and_automatic_switch_survive_a_drive_round_trip_and_restart() {
    use sixstar::ui::{Page, Portal};

    let home = Home::new("saves-round-trip");
    let first = home.folders().data;
    let second = home.root.join("drive-two");
    for (data, value) in [(&first, "first"), (&second, "second")] {
        let folder = data.join("game/data/00000000/saves");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("slot"), value).unwrap();
    }
    keep(&home, &picked(&home));
    let bus = crate::chooser::Bus::start(&home.root);
    let _asked = crate::chooser::portal(
        &bus,
        crate::chooser::Answer::InTurn(vec![
            format!("file://{}", second.display()),
            format!("file://{}", first.display()),
        ]),
    );
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        super::Parts {
            portal: Portal::at(bus.address.clone()),
            ..parts()
        },
    );
    let settled = |screen: &sixstar::ui::Screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    };
    run.handle(Event::OpenSaves);
    let first_page = run.until("first drive", settled);
    run.handle(Event::Saves(
        first_page.saves.request,
        SaveAction::Private(true),
    ));
    let private = run.until("own set", |s| settled(s) && s.saves.private);
    run.handle(Event::Saves(
        private.saves.request,
        SaveAction::Automatic(false),
    ));
    run.until("preference saved", |s| !s.saves.automatic);
    run.handle(Event::ChooseDataFolder);
    let other = run.until("second drive read", |s| {
        settled(s) && s.more.folders.data_folder.as_ref() == Some(&second)
    });
    assert!(!other.saves.private);
    assert_eq!(other.saves.rows, []);
    assert_eq!(other.saves.stored, Vec::<String>::new());
    run.handle(Event::ChooseDataFolder);
    let back = run.until("first drive read again", |s| {
        settled(s) && s.more.folders.data_folder.as_ref() == Some(&first)
    });
    assert!(back.saves.private);
    assert!(!second.join("save-store").try_exists().unwrap());
    drop(run);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    run.handle(Event::OpenSaves);
    let reopened = run.until("reopened", settled);
    assert!(reopened.saves.private);
    assert!(!reopened.saves.automatic);
    assert_eq!(reopened.saves.stored, back.saves.stored);
    let private = first.join("save-store/00000000/sets/larp");
    let slot = private.join("00000000/saves/slot");
    fs::write(&slot, b"separate").unwrap();
    say(
        &home,
        "stand-in.sh",
        "printf '%s\\n' \"$LARP_DATA_DIR\" \"$LARP_CACHE_DIR\" > received; echo '[larp exited with code 0]'",
    );
    run.handle(Event::Back);
    ready(&mut run);
    run.handle(Event::Play);
    let closed = run.until("first drive played privately", |s| {
        s.stage == Stage::Closed && s.saves.state == SaveState::Ready
    });
    let cache = first.join("game/cache/larp");
    assert!(cache.is_dir());
    let windows =
        |path: &std::path::Path| format!("Z:{}", path.to_str().unwrap().replace('/', "\\"));
    assert_eq!(
        fs::read_to_string(first.join("game/received")).unwrap(),
        format!("{}\n{}\n", windows(&private), windows(&cache))
    );
    drop(run);
    let mut state = State::open(home.folders()).unwrap();
    let store = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    let rows = store.list().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, Kind::BeforeVersion);
    assert!(rows[0].private);
    assert_eq!(closed.saves.rows[0].id, rows[0].identity());
    assert_eq!(
        fs::read(rows[0].contents().join("saves/slot")).unwrap(),
        b"separate"
    );
    assert_eq!(
        fs::read(first.join("game/data/00000000/saves/slot")).unwrap(),
        b"first"
    );
    assert_eq!(
        fs::read(second.join("game/data/00000000/saves/slot")).unwrap(),
        b"second"
    );
}

#[test]
fn a_missing_choice_blocks_play_until_recovery_and_a_failed_backup_has_no_receipt() {
    let home = Home::new("save-recovery");
    keep(&home, &picked(&home));
    let mut state = State::open(home.folders()).unwrap();
    let shared = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    fs::create_dir_all(shared.title().join("saves")).unwrap();
    fs::write(shared.title().join("saves/slot"), b"start").unwrap();
    let private = shared.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let build = sixstar::engine::saves::Build::official("r3");
    let copy = private.backup(&build, Kind::Manual).unwrap().unwrap();
    let root = private.root();
    let slot = private.title().join("saves/slot");
    fs::remove_dir_all(&root).unwrap();
    drop((private, shared, state));
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let blocked = run.until("missing set", |s| {
        s.saves.state == SaveState::Missing && matches!(s.stage, Stage::Blocked(_))
    });
    assert!(matches!(blocked.stage, Stage::Blocked(_)));
    run.handle(Event::Play);
    run.handle(Event::OpenSaves);
    let page = run.until("recovery choices", |s| s.page == sixstar::ui::Page::Saves);
    assert!(!root.try_exists().unwrap());
    assert!(!home.root.join("prepared").try_exists().unwrap());
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Restore(copy.identity()),
    ));
    let restored = run.until("recovered set", |s| {
        s.saves.request != page.saves.request && s.saves.state == SaveState::Ready
    });
    assert!(restored.saves.private);
    assert_eq!(fs::read(&slot).unwrap(), b"start");
    let fault = home.folders().data.join("save-store/00000000/writing");
    fs::write(&fault, b"occupied").unwrap();
    run.handle(Event::Saves(restored.saves.request, SaveAction::Backup));
    let failed = run.until("failure of the new request", |s| {
        s.saves.request != restored.saves.request && s.saves.state == SaveState::Failed
    });
    assert_eq!(failed.saves.rows, restored.saves.rows);
    assert_ne!(failed.saves.notice, restored.saves.notice);
    assert_eq!(fs::read(&fault).unwrap(), b"occupied");
    assert_eq!(fs::read(&slot).unwrap(), b"start");
    fs::remove_file(fault).unwrap();
    run.handle(Event::Saves(failed.saves.request, SaveAction::Refresh));
    let retried = run.until("new inventory", |s| {
        s.saves.request != failed.saves.request && s.saves.state == SaveState::Ready
    });
    assert_eq!(retried.saves.notice, None);
    run.handle(Event::Saves(retried.saves.request, SaveAction::Backup));
    let backed = run.until("manual receipt", |s| s.saves.rows.len() == 2);
    assert_eq!(backed.saves.rows[0].bytes, 5);
}

#[test]
fn a_reopened_window_reports_an_interrupted_operation_then_clears_it_on_success() {
    let home = Home::new("save-interrupted");
    keep(&home, &picked(&home));
    let data = home.folders().data;
    let stage = data.join("save-store/00000000/staging/new");
    fs::create_dir_all(&stage).unwrap();
    fs::write(stage.join("partial"), b"pending").unwrap();
    let folder = data.join("game/data/00000000/saves");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("slot"), b"unchanged").unwrap();
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    run.handle(Event::OpenSaves);
    let reopened = run.until("recovery notice", |s| {
        s.page == sixstar::ui::Page::Saves
            && s.saves.state == SaveState::Ready
            && s.saves.notice.is_some()
    });
    assert!(!stage.try_exists().unwrap());
    assert_eq!(reopened.saves.rows, []);
    run.handle(Event::Saves(reopened.saves.request, SaveAction::Backup));
    let backed = run.until("replacement receipt", |s| s.saves.rows.len() == 1);
    assert_eq!(backed.saves.rows[0].bytes, 9);
    assert_ne!(backed.saves.notice, reopened.saves.notice);
}

/// Holds the game's lock so the read of the saves that coming to the front starts waits for it,
/// and gives the lock back.
fn hold_the_saves_read(run: &mut Run, home: &Home) -> fs::File {
    let lock = lock_game(home);
    run.launcher.came_to_front();
    run.until("the saves being read", |screen| screen.saves.reading);
    lock
}

/// Coming to the front starts the read of the saves; `act` is sent right behind it, so it is
/// taken while the read still runs, and the lock is held until the screen shows the read.
fn hold_the_saves_read_for(run: &mut Run, home: &Home, act: impl FnOnce(&mut Run)) -> fs::File {
    let lock = lock_game(home);
    run.launcher.came_to_front();
    act(run);
    run.until("the saves being read", |screen| screen.saves.reading);
    lock
}

/// The target of a card's `named:<digest>` receipt, as the page's card action hands it over.
fn named_target(receipt: &str) -> SetTarget {
    match SetTarget::from_receipt(receipt) {
        Some(target @ SetTarget::Named(_)) => target,
        other => panic!("not a named set's receipt: {receipt} ({other:?})"),
    }
}

fn lock_game(home: &Home) -> fs::File {
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.folders().data.join("game.lock"))
        .expect("open the game's lock");
    lock.lock().expect("hold the game's lock");
    lock
}

/// A data folder a focus reads the saves of, rather than a new one with nothing to recover.
fn with_a_save_store(home: &Home) {
    fs::create_dir_all(home.folders().data.join("save-store")).expect("make the save store");
}

/// U4: a click on Play that falls into the read of the saves is kept and starts the game once
/// they are read, and a second click starts it no second time.
#[test]
fn a_click_on_play_during_the_read_of_the_saves_starts_once_they_are_read() {
    let home = Home::new("play-during-saves-read");
    keep(&home, &picked(&home));
    with_a_save_store(&home);
    let starts = home.root.join("starts");
    say(
        &home,
        "stand-in.sh",
        &format!("echo start >> '{}'\nexec sleep 600", starts.display()),
    );
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    let lock = hold_the_saves_read_for(&mut run, &home, |run| {
        run.handle(Event::Play);
        run.handle(Event::Play);
    });
    drop(lock);
    let shown = run.until("the read answered", |screen| !screen.saves.reading);
    assert!(
        matches!(shown.stage, Stage::Getting(_) | Stage::Running(_)),
        "{:?}",
        shown.stage
    );
    run.until("the game running", |screen| {
        matches!(screen.stage, Stage::Running(_))
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !starts.exists() {
        assert!(Instant::now() < deadline, "the stand-in did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(&starts)
            .expect("the stand-in started")
            .lines()
            .count(),
        1
    );
    run.handle(Event::Stop);
    run.until("the game stopped", |screen| {
        matches!(screen.stage, Stage::Stopped | Stage::Closed)
    });
    // Another look at the saves starts the game no second time.
    let lock = hold_the_saves_read(&mut run, &home);
    drop(lock);
    let again = run.until("the saves read again", |screen| !screen.saves.reading);
    assert!(
        !matches!(again.stage, Stage::Getting(_) | Stage::Running(_)),
        "{:?}",
        again.stage
    );
    assert_eq!(
        fs::read_to_string(&starts)
            .expect("the stand-in started")
            .lines()
            .count(),
        1
    );
}

/// U4: the click kept over a read of the saves is dropped when the person picks another folder or
/// build, closes the window, or a question opens.
#[test]
fn a_click_on_play_during_the_read_of_the_saves_is_dropped_by_a_change() {
    let stand_in = |home: &Home| {
        let starts = home.root.join("starts");
        say(
            home,
            "stand-in.sh",
            &format!("echo start >> '{}'\nexec sleep 600", starts.display()),
        );
        starts
    };
    // Another folder.
    {
        let home = Home::new("play-during-read-folder");
        keep(&home, &picked(&home));
        with_a_save_store(&home);
        let starts = stand_in(&home);
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        home.exe("other-game/game.exe");
        let other = home.game_folder("other-game");
        let lock = hold_the_saves_read_for(&mut run, &home, |run| {
            run.handle(Event::Play);
            run.handle(Event::Typed(Which::Folder, other));
        });
        drop(lock);
        let shown = run.until("the read answered", |screen| !screen.saves.reading);
        assert!(
            !matches!(shown.stage, Stage::Getting(_) | Stage::Running(_)),
            "{:?}",
            shown.stage
        );
        assert!(
            !starts.exists(),
            "the game started after another folder was picked"
        );
    }
    // Another build.
    {
        let home = Home::new("play-during-read-build");
        let mut settings = picked(&home);
        settings.build = Some("fast".into());
        keep(&home, &settings);
        with_a_save_store(&home);
        let starts = stand_in(&home);
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        // No list offers it, so another one can be picked without an install.
        run.until("the build that is gone", |screen| {
            matches!(screen.stage, Stage::Failed(_))
        });
        let lock = hold_the_saves_read_for(&mut run, &home, |run| {
            run.handle(Event::Play);
            run.handle(Event::ChooseBuild(BuildRef::Official));
        });
        drop(lock);
        let shown = run.until("the read answered", |screen| !screen.saves.reading);
        assert!(
            !matches!(shown.stage, Stage::Getting(_) | Stage::Running(_)),
            "{:?}",
            shown.stage
        );
        assert!(
            !starts.exists(),
            "the game started after another build was picked"
        );
    }
    // The window closes.
    {
        let home = Home::new("play-during-read-close");
        keep(&home, &picked(&home));
        with_a_save_store(&home);
        let starts = stand_in(&home);
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        let lock = hold_the_saves_read_for(&mut run, &home, |run| {
            run.handle(Event::Play);
            run.handle(Event::StopAndClose);
        });
        drop(lock);
        let shown = run.until("the read answered", |screen| !screen.saves.reading);
        assert!(shown.close, "the window did not close");
        assert!(
            !matches!(shown.stage, Stage::Getting(_) | Stage::Running(_)),
            "{:?}",
            shown.stage
        );
        assert!(!starts.exists(), "the game started as the window closed");
    }
    // A question opens: the game's changed settings, while the read still runs.
    {
        let home = Home::new("play-during-read-question");
        let mut settings = picked(&home);
        settings.profile = Profile::named("balanced".to_owned());
        keep(&home, &settings);
        with_a_save_store(&home);
        let starts = stand_in(&home);
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        let title = home.folders().data.join("game/data/00000000");
        fs::create_dir_all(title.join("saves")).expect("make the saves folder");
        fs::write(title.join("saves/slot"), b"old").expect("write progress");
        fs::write(title.join("settings.ini"), "gamma = 12\n").expect("write a change");
        let lock = lock_game(&home);
        // Another setting moves the key the last check was asked for, so coming to the front looks
        // at larp's files again even while the first look still runs.
        run.handle(Event::SetGraphics("LARP_HDR".into(), "on".into()));
        run.launcher.came_to_front();
        run.handle(Event::Play);
        run.until("the question opened", |screen| screen.changes.showing);
        drop(lock);
        let shown = run.until("the read answered", |screen| !screen.saves.reading);
        assert!(shown.changes.showing, "the question went");
        assert!(
            !matches!(shown.stage, Stage::Getting(_) | Stage::Running(_)),
            "{:?}",
            shown.stage
        );
        assert!(!starts.exists(), "the game started under the question");
    }
}

/// U4: a click on Play kept over the read of the saves is dropped when a chooser or any question
/// opens over the page, instead of starting the game behind it.
#[test]
fn a_kept_click_on_play_is_dropped_by_a_chooser_or_question() {
    for what in ["a chooser", "a question"] {
        let home = Home::new("play-during-read-open");
        keep(&home, &picked(&home));
        with_a_save_store(&home);
        let starts = home.root.join("starts");
        say(
            &home,
            "stand-in.sh",
            &format!("echo start >> '{}'\nexec sleep 600", starts.display()),
        );
        let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
        ready(&mut run);
        let lock = hold_the_saves_read_for(&mut run, &home, |run| {
            run.handle(Event::Play);
            if what == "a chooser" {
                run.handle(Event::ChooseFolder);
            } else {
                run.launcher.question_opened();
            }
        });
        drop(lock);
        let shown = run.until("the read answered", |screen| !screen.saves.reading);
        assert!(
            !matches!(shown.stage, Stage::Getting(_) | Stage::Running(_)),
            "{what}: {:?}",
            shown.stage
        );
        run.during(Duration::from_millis(300));
        assert!(!starts.exists(), "{what}: the game started over it");
    }
}

/// U4: a click kept over the saves read also waits while the system check has not answered, and
/// starts once both have.
#[test]
fn a_kept_click_on_play_waits_for_the_first_check_too() {
    let home = Home::new("play-during-read-and-check");
    keep(&home, &picked(&home));
    fs::create_dir_all(home.folders().data).expect("make the data folder");
    let starts = home.root.join("starts");
    say(
        &home,
        "stand-in.sh",
        &format!("echo start >> '{}'\nexec sleep 600", starts.display()),
    );
    let check = FakeCheck::default();
    let problems = std::sync::Arc::clone(&check.problems);
    let held_check = problems.lock().expect("hold the check");
    let mut run = Run::start_with(&home, &check, parts());
    assert_eq!(run.next().stage, Stage::Checking);
    let lock = lock_game(&home);
    run.handle(Event::OpenSaves);
    run.until("the saves being read", |screen| screen.saves.reading);
    run.handle(Event::Play);
    drop(lock);
    let answered = run.until("the saves read", |screen| !screen.saves.reading);
    assert_eq!(
        answered.stage,
        Stage::Checking,
        "the game started before the check answered"
    );
    assert!(!starts.exists());
    drop(held_check);
    // The first look at larp's files follows the check, and the start follows that look.
    run.until("the game starting", |screen| {
        matches!(screen.stage, Stage::Getting(_) | Stage::Running(_))
    });
}

/// U6, F7: a switch of the save sets that already moved the files records its choice for the game,
/// build and data folder it ran for, even when the window typed another game and closed before
/// the answer came.
#[test]
fn a_save_set_switch_is_recorded_for_the_game_whose_files_moved() {
    let home = Home::new("switch-stale-close");
    with_progress(&home);
    let old = home.settings();
    let old_game = old.game_folder.expect("the old game");
    let title = sixstar::engine::find::title_id(&old_game).expect("the title");
    let other = home.game_folder("other-game");
    home.exe("other-game/game.exe");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    assert!(!page.saves.private);
    let lock = lock_game(&home);
    run.handle(Event::Saves(page.saves.request, SaveAction::Private(true)));
    run.until("the switch under way", |screen| {
        screen.saves.state == SaveState::Working
    });
    run.handle(Event::Back);
    run.handle(Event::Typed(Which::Folder, other.clone()));
    run.until("the other game", |screen| {
        screen.folder.path() == Some(other.as_path())
    });
    drop(lock);
    drop(run);
    let settings = home.settings();
    assert_eq!(settings.game_folder.as_deref(), Some(other.as_path()));
    assert!(
        settings.uses_private_saves(&home.folders().data, title),
        "{settings:?}"
    );
    let copied = home.folders().data.join(format!(
        "save-store/{title:08X}/sets/larp/{title:08X}/saves/slot"
    ));
    assert_eq!(
        fs::read(&copied)
            .expect("the private set copied")
            .as_slice(),
        b"old"
    );
}

/// U6: closing the window finishes a switch between shared and separate saves that was still
/// copying, and the next start shows the switched set.
#[test]
fn closing_the_window_finishes_a_switch_between_save_sets() {
    let home = Home::new("close-finishes-switch");
    let folder = with_progress(&home);
    // A larger set than a few bytes, so the copy still runs as the window closes.
    fs::write(folder.join("slot"), vec![b'a'; 2 << 20]).expect("write the progress");
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    assert!(!page.saves.private);
    let lock = lock_game(&home);
    run.handle(Event::Saves(page.saves.request, SaveAction::Private(true)));
    run.until("the switch under way", |screen| {
        screen.saves.state == SaveState::Working
    });
    drop(lock);
    drop(run);
    let private = home.folders().data.join("save-store/00000000/sets/larp");
    let copied = private.join("00000000/saves/slot");
    assert_eq!(
        fs::read(&copied)
            .expect("the separate set was copied")
            .len(),
        2 << 20,
        "the switch was cut off halfway"
    );
    let mut next = Run::start_with(&home, &FakeCheck::default(), parts());
    next.handle(Event::OpenSaves);
    let shown = next.until("the switched set", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    assert!(shown.saves.private, "the switch went back");
}

/// A switch that copied the saves is recorded although the look after the copy fails: the game
/// would go on in the shared saves, and the next switch would show the old copy in place of what
/// was played since.
#[test]
fn a_switch_is_recorded_when_the_look_after_its_copy_fails() {
    let home = Home::new("switch-then-look-fails");
    with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    // The copy reads no backups, and the look after it does.
    let store = home.folders().data.join("save-store/00000000");
    fs::create_dir_all(&store).expect("make the title's store");
    fs::write(store.join("backups"), b"no folder").expect("spoil the backups");
    run.handle(Event::Saves(page.saves.request, SaveAction::Private(true)));
    run.until("the switch under way", |screen| {
        screen.saves.state == SaveState::Working
    });
    run.until("its look failed", |screen| {
        screen.saves.state == SaveState::Failed
    });
    assert_eq!(
        fs::read(store.join("sets/larp/00000000/saves/slot")).expect("the separate set copied"),
        b"old"
    );
    assert!(home.settings().uses_private_saves(&home.folders().data, 0));
}

#[test]
fn save_sets_copy_rename_export_import_use_and_delete_over_the_worker() {
    use std::io::Write as _;

    let home = Home::new("sets-worker");
    let folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("the save sets", |screen| {
        screen.page == Page::Saves
            && screen.saves.state == SaveState::Ready
            && screen.saves.sets.len() == 1
            && screen.saves.sets[0].progress
    });
    let shared = page.saves.sets[0].clone();
    assert_eq!(shared.title, "Shared saves");
    assert!(shared.in_play);
    assert!(shared.copy && shared.export && !shared.delete && !shared.use_right);

    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Copy(SetTarget::Shared),
    ));
    let copied = run.until("a copied set", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Shared saves copy" && card.naming == 1)
    });
    let copy = copied
        .saves
        .sets
        .iter()
        .find(|card| card.title == "Shared saves copy" && card.naming == 1)
        .cloned()
        .expect("the new card");
    assert!(copy.second.contains("Copied from Shared saves"));
    assert!(copy.copy && copy.rename && copy.export && copy.delete && copy.use_right);
    assert_eq!(copied.saves.open, copy.key);
    assert_eq!(copied.saves.open_serial, 1);
    let identity = copy
        .receipt
        .strip_prefix("named:")
        .expect("a named receipt");
    assert_eq!(identity.len(), 64);

    run.handle(Event::Saves(
        copied.saves.request,
        SaveAction::Rename(named_target(&copy.receipt), "Run A".into()),
    ));
    let named = run.until("a renamed set", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Run A" && card.naming == 0)
    });
    let run_a = named
        .saves
        .sets
        .iter()
        .find(|card| card.title == "Run A")
        .cloned()
        .expect("Run A");
    run.handle(Event::Saves(
        named.saves.request,
        SaveAction::RenameStart(named_target(&run_a.receipt)),
    ));
    let renaming = run.until("the rename box", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Run A" && card.naming == 2)
    });
    run.handle(Event::Saves(
        renaming.saves.request,
        SaveAction::Rename(named_target(&run_a.receipt), String::new()),
    ));
    let empty = run.until("an empty name refused", |screen| {
        screen.saves.sets.iter().any(|card| {
            card.title == "Run A"
                && card.naming == 2
                && card.rename_problem.contains("Enter a name")
        })
    });
    run.handle(Event::Saves(
        empty.saves.request,
        SaveAction::CancelNaming(named_target(&run_a.receipt)),
    ));
    let closed =
        run.until("the rename box closed", |screen| {
            screen.saves.sets.iter().any(|card| {
                card.title == "Run A" && card.naming == 0 && card.rename_problem.is_empty()
            })
        });

    run.handle(Event::Saves(
        closed.saves.request,
        SaveAction::Copy(named_target(&run_a.receipt)),
    ));
    let second = run.until("a second copy", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Run A copy" && card.naming == 1)
    });
    let second_card = second
        .saves
        .sets
        .iter()
        .find(|card| card.title == "Run A copy" && card.naming == 1)
        .cloned()
        .expect("the second copy");
    run.handle(Event::Saves(
        second.saves.request,
        SaveAction::Rename(named_target(&second_card.receipt), "run a".into()),
    ));
    let taken = run.until("a taken name refused", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Run A copy" && card.rename_problem.contains("taken"))
    });
    let taken_card = taken
        .saves
        .sets
        .iter()
        .find(|card| card.title == "Run A copy" && card.naming == 1)
        .cloned()
        .expect("still naming");
    assert!(taken_card.rename_problem.contains("taken"));
    run.handle(Event::Saves(
        taken.saves.request,
        SaveAction::CancelNaming(named_target(&second_card.receipt)),
    ));
    let kept = run.until("given name kept", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Run A copy" && card.naming == 0)
    });

    fs::write(folder.join("slot"), b"changed-longer").unwrap();
    run.handle(Event::Saves(
        kept.saves.request,
        SaveAction::Export(named_target(&run_a.receipt)),
    ));
    let typing = run.until("the export path box", |screen| {
        screen
            .saves
            .typing
            .as_ref()
            .is_some_and(|typed| typed.export && !typed.why.is_empty())
    });
    let out = home.root.join("out.zip");
    run.handle(Event::Saves(
        typing.saves.request,
        SaveAction::ExportPath(out.display().to_string()),
    ));
    let exported = run.until("the export done", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Run A" && card.done.contains("out.zip"))
    });
    assert_eq!(
        exported
            .saves
            .sets
            .iter()
            .find(|card| card.title == "Run A")
            .expect("Run A")
            .done,
        "Exported to ~/out.zip."
    );
    assert!(out.exists());
    run.handle(Event::Back);
    run.until("Play", |screen| screen.page == Page::Main);
    run.handle(Event::OpenSaves);
    let back = run.until("Saves again", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    assert!(back.saves.sets.iter().all(|card| card.done.is_empty()));

    run.handle(Event::Saves(back.saves.request, SaveAction::Import));
    let import_box = run.until("the import path box", |screen| {
        screen
            .saves
            .typing
            .as_ref()
            .is_some_and(|typed| !typed.export)
    });
    let before_import = import_box
        .saves
        .sets
        .iter()
        .filter(|card| card.second.contains("Imported"))
        .count();
    run.handle(Event::Saves(
        import_box.saves.request,
        SaveAction::ImportPath(out.display().to_string()),
    ));
    let imported = run.until("an imported set", |screen| {
        screen
            .saves
            .sets
            .iter()
            .filter(|card| card.second.contains("Imported"))
            .count()
            > before_import
    });
    let imported_card = imported
        .saves
        .sets
        .iter()
        .find(|card| card.naming == 1 && card.second.contains("Imported"))
        .cloned()
        .expect("the imported card");
    assert_eq!(imported.saves.open, imported_card.key);
    run.handle(Event::Saves(
        imported.saves.request,
        SaveAction::CancelNaming(named_target(&imported_card.receipt)),
    ));
    let after_import = run.until("the imported name kept", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|card| card.receipt == imported_card.receipt && card.naming == 0)
    });

    let wrong = home.root.join("wrong.zip");
    let mut archive = zip::ZipWriter::new(fs::File::create(&wrong).unwrap());
    archive
        .start_file(
            "11111111/saves/slot",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    archive.write_all(b"x").unwrap();
    archive.finish().unwrap();
    let count = after_import.saves.sets.len();
    run.handle(Event::Saves(after_import.saves.request, SaveAction::Import));
    let wrong_box = run.until("the second import box", |screen| {
        screen
            .saves
            .typing
            .as_ref()
            .is_some_and(|typed| !typed.export)
    });
    run.handle(Event::Saves(
        wrong_box.saves.request,
        SaveAction::ImportPath(wrong.display().to_string()),
    ));
    let refused = run.until("the wrong archive refused", |screen| {
        screen.saves.set_problem.contains("another game")
    });
    assert_eq!(refused.saves.sets.len(), count);

    run.handle(Event::Saves(
        refused.saves.request,
        SaveAction::Use(named_target(&run_a.receipt)),
    ));
    let asked = run.until("the use question", |screen| screen.saves.question.is_some());
    let question = asked.saves.question.clone().expect("the question");
    assert!(question.text.contains("Run A"), "{}", question.text);
    assert!(question.text.contains("Shared saves"), "{}", question.text);
    assert!(
        question.text.contains("backed up first"),
        "{}",
        question.text
    );
    assert_eq!(question.risky_text, "USE");
    assert_eq!(question.card, run_a.key);
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(false)));
    let cancelled = run.until("the use question cancelled", |screen| {
        screen.saves.question.is_none()
            && screen.saves.sets.iter().any(|card| card.title == "Run A")
    });
    run.handle(Event::Saves(
        cancelled.saves.request,
        SaveAction::Use(named_target(&run_a.receipt)),
    ));
    let asked = run.until("the use question again", |screen| {
        screen.saves.question.is_some()
    });
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    let moved = run.until("the moved set", |screen| {
        screen.saves.state == SaveState::Ready
            && screen.saves.sets.iter().all(|card| card.title != "Run A")
            && screen
                .saves
                .sets
                .iter()
                .any(|card| card.title == "Shared saves")
    });
    let shared_size = run_a.second.split("  /  ").next().unwrap_or_default();
    let played = moved
        .saves
        .sets
        .iter()
        .find(|card| card.title == "Shared saves")
        .cloned()
        .expect("shared");
    assert_eq!(played.second, shared_size);
    assert!(played.in_play);
    let safety = moved
        .saves
        .rows
        .first()
        .cloned()
        .expect("the safety backup");
    assert!(
        safety.detail.contains("Before restore"),
        "{}",
        safety.detail
    );
    assert_eq!(safety.set, "Shared saves");
    assert!(safety.bytes > 0);

    let victim = moved
        .saves
        .sets
        .iter()
        .find(|card| card.title == "Run A copy")
        .cloned()
        .expect("the second copy");
    run.handle(Event::Saves(
        moved.saves.request,
        SaveAction::Delete(named_target(&victim.receipt)),
    ));
    let deleting = run.until("the delete question", |screen| {
        screen.saves.question.is_some()
    });
    let question = deleting.saves.question.clone().expect("the question");
    assert!(question.text.contains("Run A copy"), "{}", question.text);
    assert!(
        question.text.contains("This can't be undone"),
        "{}",
        question.text
    );
    assert_eq!(question.risky_text, "DELETE");
    run.handle(Event::Saves(
        deleting.saves.request,
        SaveAction::Answer(true),
    ));
    let deleted = run.until("the set deleted", |screen| {
        screen.saves.state == SaveState::Ready
            && screen
                .saves
                .sets
                .iter()
                .all(|card| card.title != "Run A copy")
    });
    assert!(
        deleted
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Shared saves")
    );

    let safety = deleted
        .saves
        .rows
        .first()
        .cloned()
        .expect("the safety backup");
    run.handle(Event::Saves(
        deleted.saves.request,
        SaveAction::Delete(SetTarget::Backup(safety.id.clone())),
    ));
    let backup_question = run.until("the backup question", |screen| {
        screen.saves.question.is_some()
    });
    let question = backup_question
        .saves
        .question
        .clone()
        .expect("the question");
    assert!(question.text.contains("Shared saves"), "{}", question.text);
    assert!(question.text.contains(&safety.date), "{}", question.text);
    assert!(question.text.contains("backup"), "{}", question.text);
    run.handle(Event::Saves(
        backup_question.saves.request,
        SaveAction::Answer(true),
    ));
    let gone = run.until("the backup deleted", |screen| {
        screen.saves.state == SaveState::Ready
            && screen.saves.rows.iter().all(|row| row.id != safety.id)
    });
    assert!(
        gone.saves
            .sets
            .iter()
            .any(|card| card.title == "Shared saves")
    );
}

#[test]
fn deleting_a_builds_own_set_asks_about_its_play_and_refuses_a_changed_tree() {
    let home = Home::new("sets-own-delete");
    let folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(page.saves.request, SaveAction::Private(true)));
    let private = run.until("separate saves", |screen| {
        screen.saves.private
            && screen.saves.state == SaveState::Ready
            && screen
                .saves
                .sets
                .iter()
                .any(|card| card.title == "larp (official) saves" && card.in_play)
    });
    run.handle(Event::Saves(private.saves.request, SaveAction::Backup));
    let backed = run.until("a backup of the own set", |screen| {
        screen.saves.rows.len() == 1
    });
    let own_title = "larp (official) saves";
    let own = backed
        .saves
        .sets
        .iter()
        .find(|card| card.title == own_title)
        .cloned()
        .expect("the own card");
    let identity = own.receipt.strip_prefix("own::").expect("the own receipt");
    let target = SetTarget::Own {
        build: String::new(),
        identity: identity.to_owned(),
    };
    run.handle(Event::Saves(
        backed.saves.request,
        SaveAction::Delete(target),
    ));
    let asked = run.until("the own set's question", |screen| {
        screen.saves.question.is_some()
    });
    let question = asked.saves.question.clone().expect("the question");
    assert!(question.text.contains(own_title), "{}", question.text);
    assert!(
        question
            .text
            .contains("larp (official) will play the shared saves again"),
        "{}",
        question.text
    );
    assert!(
        question.text.contains("last backed up"),
        "{}",
        question.text
    );
    fs::write(
        home.folders()
            .data
            .join("save-store/00000000/sets/larp/00000000/saves/late"),
        b"late",
    )
    .unwrap();
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    let changed = run.until("the changed tree refused", |screen| {
        screen.saves.state == SaveState::Ready
            && screen
                .saves
                .sets
                .iter()
                .any(|card| card.title == own_title && card.problem.contains("changed"))
    });
    assert!(changed.saves.private);
    assert!(
        home.folders()
            .data
            .join("save-store/00000000/sets/larp/00000000/saves/late")
            .exists()
    );
    let fresh = changed
        .saves
        .sets
        .iter()
        .find(|card| card.title == own_title)
        .cloned()
        .expect("the own card");
    let fresh_identity = fresh
        .receipt
        .strip_prefix("own::")
        .expect("the own receipt");
    assert_ne!(fresh_identity, identity);
    run.handle(Event::Saves(
        changed.saves.request,
        SaveAction::Delete(SetTarget::Own {
            build: String::new(),
            identity: fresh_identity.to_owned(),
        }),
    ));
    let asked = run.until("the own set's question again", |screen| {
        screen.saves.question.is_some()
    });
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    let deleted = run.until("the own set deleted", |screen| {
        screen.saves.state == SaveState::Ready
            && !screen.saves.private
            && screen.saves.sets.iter().all(|card| card.title != own_title)
            && screen
                .saves
                .sets
                .iter()
                .any(|card| card.title == "Shared saves" && card.in_play)
    });
    assert!(
        deleted
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Shared saves" && card.in_play)
    );
    assert_eq!(fs::read(folder.join("slot")).unwrap(), b"old");
    assert!(deleted.saves.rows.iter().any(|row| row.set == "larp saves"));
    assert!(!home.settings().uses_private_saves(&home.folders().data, 0));
    assert!(
        !home
            .folders()
            .data
            .join("save-store/00000000/sets/larp")
            .exists()
    );
}

#[test]
fn stale_or_changed_clicks_never_remove_another_set_and_a_held_lock_refuses() {
    let home = Home::new("sets-stale");
    let folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    let mut request = page.saves.request;
    for expected in ["Shared saves copy", "Shared saves copy 2"] {
        run.handle(Event::Saves(request, SaveAction::Copy(SetTarget::Shared)));
        let next = run.until(expected, |screen| {
            screen.saves.sets.iter().any(|card| card.title == expected)
        });
        request = next.saves.request;
    }
    let named = run.until("both copies", |screen| {
        screen
            .saves
            .sets
            .iter()
            .filter(|card| card.title.starts_with("Shared saves copy"))
            .count()
            == 2
    });
    let first = named
        .saves
        .sets
        .iter()
        .find(|card| card.title == "Shared saves copy")
        .cloned()
        .expect("first");
    let second = named
        .saves
        .sets
        .iter()
        .find(|card| card.title == "Shared saves copy 2")
        .cloned()
        .expect("second");

    run.handle(Event::Saves(
        named.saves.request - 1,
        SaveAction::Copy(SetTarget::Shared),
    ));
    let stale = run.until("the stale click refused", |screen| {
        screen.saves.notice.as_deref() == Some("The saves changed. Try again.")
    });
    assert_eq!(stale.saves.sets.len(), named.saves.sets.len());

    run.handle(Event::Saves(
        stale.saves.request,
        SaveAction::Delete(named_target(&first.receipt)),
    ));
    let asked = run.until("the delete question", |screen| {
        screen.saves.question.is_some()
    });
    let number = first.key.strip_prefix("named:").expect("a named key");
    fs::remove_dir_all(
        home.folders()
            .data
            .join("save-store/00000000/named")
            .join(number),
    )
    .unwrap();
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    let refused = run.until("the gone set refused", |screen| {
        screen.saves.notice.as_deref() == Some("The saves changed. Try again.")
            && screen
                .saves
                .sets
                .iter()
                .any(|card| card.title == "Shared saves copy 2")
    });
    assert!(refused.saves.sets.iter().all(|card| card.key != first.key));
    assert!(
        home.folders()
            .data
            .join("save-store/00000000/named")
            .join(second.key.strip_prefix("named:").expect("a key"))
            .exists()
    );

    let lock = lock_game(&home);
    run.handle(Event::Saves(
        refused.saves.request,
        SaveAction::Delete(named_target(&second.receipt)),
    ));
    let asked = run.until("the delete question with the lock held", |screen| {
        screen.saves.question.is_some()
    });
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    let blocked = run.until("the held delete refused", |screen| {
        screen.saves.state != SaveState::Working
            && (screen.saves.sets.iter().any(|card| {
                card.title == "Shared saves copy 2" && card.problem.contains("still running")
            }) || screen
                .saves
                .notice
                .as_deref()
                .is_some_and(|notice| notice.contains("still running")))
    });
    assert!(
        blocked
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Shared saves copy 2")
    );
    assert_eq!(fs::read(folder.join("slot")).unwrap(), b"old");
    drop(lock);
    let after = run.until("the lock gone", |screen| {
        matches!(screen.saves.state, SaveState::Ready | SaveState::Failed)
    });
    let after = if after.saves.state == SaveState::Failed {
        run.handle(Event::Saves(after.saves.request, SaveAction::Refresh));
        run.until("the saves read again", |screen| {
            screen.saves.state == SaveState::Ready
        })
    } else {
        after
    };
    assert!(
        after
            .saves
            .sets
            .iter()
            .any(|card| card.title == "Shared saves copy 2")
    );
}

#[test]
fn a_link_in_a_named_set_names_its_folder_and_a_retry_deletes_it() {
    use std::os::unix::fs::symlink;

    let home = Home::new("sets-link");
    let _folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Copy(SetTarget::Shared),
    ));
    let copied = run.until("a copy", |screen| {
        screen.saves.sets.iter().any(|card| card.naming == 1)
    });
    let card = copied
        .saves
        .sets
        .iter()
        .find(|card| card.naming == 1)
        .cloned()
        .expect("the copy");
    run.handle(Event::Saves(
        copied.saves.request,
        SaveAction::CancelNaming(named_target(&card.receipt)),
    ));
    let kept = run.until("named", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|set| set.receipt == card.receipt && set.naming == 0)
    });
    let number = card.key.strip_prefix("named:").expect("a named key");
    let files = home
        .folders()
        .data
        .join("save-store/00000000/named")
        .join(number)
        .join("files");
    symlink("/nowhere", files.join("saves/link")).unwrap();
    run.handle(Event::Saves(
        kept.saves.request,
        SaveAction::Delete(named_target(&card.receipt)),
    ));
    let asked = run.until("delete asked", |screen| screen.saves.question.is_some());
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    let refused = run.until("the link refused", |screen| {
        screen.saves.state == SaveState::Ready
            && screen.saves.sets.iter().any(|set| {
                set.receipt == card.receipt
                    && set.problem.contains("Remove links")
                    && set.problem.contains(&format!("named/{number}"))
            })
    });
    assert!(files.exists());
    assert!(
        refused
            .saves
            .sets
            .iter()
            .any(|set| set.receipt == card.receipt)
    );
    fs::remove_file(files.join("saves/link")).unwrap();
    run.handle(Event::Saves(
        refused.saves.request,
        SaveAction::Delete(named_target(&card.receipt)),
    ));
    let asked = run.until("delete asked again", |screen| {
        screen.saves.question.is_some()
    });
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    run.until("the set deleted", |screen| {
        screen
            .saves
            .sets
            .iter()
            .all(|set| set.receipt != card.receipt)
    });
}

#[test]
fn export_and_import_ask_the_desktop_with_their_names_and_choices() {
    use crate::chooser::{Answer, Asked, Bus, filters, portal};
    use sixstar::ui::Portal;

    let home = Home::new("sets-chooser");
    let _folder = with_progress(&home);
    let bus = Bus::start(&home.root);
    let out = home.root.join("exported.zip");
    let import_folder = home.root.join("imported-folder/00000000");
    fs::create_dir_all(import_folder.join("saves")).unwrap();
    fs::write(import_folder.join("saves/slot"), b"other").unwrap();
    let uri = |path: &std::path::Path| format!("file://{}", path.display());
    let asked = portal(
        &bus,
        Answer::InTurn(vec![
            uri(&out),
            uri(&out),
            uri(import_folder.parent().unwrap()),
        ]),
    );
    let mut setup = parts();
    setup.portal = Portal::at(bus.address.clone());
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Copy(SetTarget::Shared),
    ));
    let copied = run.until("a copy", |screen| {
        screen.saves.sets.iter().any(|card| card.naming == 1)
    });
    let card = copied
        .saves
        .sets
        .iter()
        .find(|card| card.naming == 1)
        .cloned()
        .expect("the copy");
    run.handle(Event::Saves(
        copied.saves.request,
        SaveAction::Rename(named_target(&card.receipt), "Run A".into()),
    ));
    let named = run.until("Run A", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|set| set.title == "Run A" && set.naming == 0)
    });
    let run_a = named
        .saves
        .sets
        .iter()
        .find(|set| set.title == "Run A")
        .cloned()
        .expect("Run A");

    run.handle(Event::Saves(
        named.saves.request,
        SaveAction::Export(named_target(&run_a.receipt)),
    ));
    assert_eq!(
        asked.recv().expect("the save window was asked"),
        Asked {
            method: "SaveFile".to_owned(),
            title: "Export save set".to_owned(),
            directory: false,
            current_folder: None,
            current_name: Some("sixstar-saves-Run A-2026-12-22.zip".to_owned()),
            filters: filters("Archives", "zip"),
        }
    );
    let exported = run.until("exported", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|set| set.title == "Run A" && set.done == "Exported to ~/exported.zip.")
    });
    assert!(out.exists());

    run.handle(Event::Saves(exported.saves.request, SaveAction::Import));
    assert_eq!(
        asked.recv().expect("the archive chooser was asked"),
        Asked {
            method: "OpenFile".to_owned(),
            title: "Import save set".to_owned(),
            directory: false,
            current_folder: None,
            current_name: None,
            filters: filters("Archives", "zip"),
        }
    );
    let imported = run.until("imported", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|set| set.naming == 1 && set.second.contains("Imported"))
    });
    let imported_card = imported
        .saves
        .sets
        .iter()
        .find(|set| set.naming == 1 && set.second.contains("Imported"))
        .cloned()
        .expect("the imported set");
    run.handle(Event::Saves(
        imported.saves.request,
        SaveAction::CancelNaming(named_target(&imported_card.receipt)),
    ));
    let settled = run.until("named", |screen| {
        screen.saves.sets.iter().all(|set| set.naming == 0)
    });

    run.handle(Event::Saves(
        settled.saves.request,
        SaveAction::ImportFolder,
    ));
    assert_eq!(
        asked.recv().expect("the folder chooser was asked"),
        Asked {
            method: "OpenFile".to_owned(),
            title: "Import save set folder".to_owned(),
            directory: true,
            current_folder: None,
            current_name: None,
            filters: Vec::new(),
        }
    );
    run.until("the folder imported", |screen| {
        screen
            .saves
            .sets
            .iter()
            .any(|set| set.naming == 1 && set.second.contains("Imported"))
    });
}

#[test]
fn the_save_garage_link_opens_its_page_in_the_browser() {
    let home = Home::new("saves-save-garage");
    with_progress(&home);
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = std::sync::Arc::clone(&opened);
    let mut setup = parts();
    setup.open_browser = Some(std::sync::Arc::new(move |address: &str| {
        seen.lock().unwrap().push(address.to_owned());
        Ok(())
    }));
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    let url = "https://github.com/NotHGM/save-garage";
    let count = |opened: &std::sync::Mutex<Vec<String>>, want: usize| {
        let end = Instant::now() + Duration::from_secs(5);
        while opened.lock().unwrap().len() < want && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            opened.lock().unwrap().as_slice(),
            vec![url.to_owned(); want]
        );
    };
    run.handle(Event::Saves(page.saves.request, SaveAction::OpenSaveGarage));
    count(&opened, 1);

    // A save operation in flight does not hold the link.
    let lock = lock_game(&home);
    run.handle(Event::Saves(page.saves.request, SaveAction::Private(true)));
    let working = run.until("the switch under way", |screen| {
        screen.saves.state == SaveState::Working
    });
    run.handle(Event::Saves(
        working.saves.request,
        SaveAction::OpenSaveGarage,
    ));
    count(&opened, 2);
    drop(lock);
    run.until("the switch done", |screen| {
        screen.saves.state == SaveState::Ready
    });

    // A running game does not hold the link either.
    say(&home, "stand-in.sh", "exec sleep 1000");
    run.handle(Event::Play);
    let playing = run.until("the game running on Saves", |screen| {
        matches!(screen.stage, Stage::Running(_))
            && screen.page == Page::Saves
            && screen.saves.state == SaveState::Playing
    });
    run.handle(Event::Saves(
        playing.saves.request,
        SaveAction::OpenSaveGarage,
    ));
    count(&opened, 3);
    run.handle(Event::Stop);
    run.until("the game stopped", |screen| {
        matches!(
            screen.stage,
            Stage::Closed | Stage::Stopped | Stage::Crashed(_)
        )
    });
}

#[test]
fn play_does_not_start_while_a_set_operation_works() {
    let home = Home::new("sets-play-wait");
    let _folder = with_progress(&home);
    let starts = home.root.join("starts");
    say(
        &home,
        "stand-in.sh",
        &format!("echo start >> '{}'\nexec sleep 600", starts.display()),
    );
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    let lock = lock_game(&home);
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Copy(SetTarget::Shared),
    ));
    run.handle(Event::Play);
    let working = run.until("the copy under way", |screen| {
        screen.saves.state == SaveState::Working
    });
    assert!(matches!(working.stage, Stage::Blocked(_)));
    assert!(working.saves.sets.iter().any(|set| set.work == "Copying…"));
    let later = run.until("the copy refused by the lock", |screen| {
        screen.saves.state != SaveState::Working
    });
    let rest = run.during(Duration::from_millis(300));
    assert!(!starts.exists(), "Play started while the copy worked");
    for shown in std::iter::once(&working)
        .chain(std::iter::once(&later))
        .chain(rest.iter())
    {
        assert!(
            !matches!(shown.stage, Stage::Getting(_) | Stage::Running(_)),
            "{:?}",
            shown.stage
        );
    }
    drop(lock);
}

/// D3: with a restore's cleanup pending because the backups folder isn't writable, Play and Saves
/// say what blocks it and where TRY AGAIN is, and TRY AGAIN finishes it once the folder allows.
#[test]
fn a_restore_whose_cleanup_waits_says_what_blocks_play_and_where_to_retry() {
    use std::os::unix::fs::PermissionsExt;

    const WHY: &str =
        "Cleanup is pending because the save folder isn't writable. Press TRY AGAIN on Saves.";
    let home = Home::new("saves-restore-cleanup");
    keep(&home, &picked(&home));
    let slot = home.folders().data.join("game/data/00000000/saves/slot");
    fs::create_dir_all(slot.parent().expect("the saves folder")).expect("make the saves folder");
    fs::write(&slot, b"old").expect("write progress");
    say(
        &home,
        "stand-in.sh",
        &format!(
            "printf new > '{}'\necho '[larp exited with code 0]'",
            slot.display()
        ),
    );
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.saves_read();
    run.handle(Event::Play);
    let first = run.until("the first game ended", |screen| {
        matches!(screen.stage, Stage::Closed | Stage::Stopped) && !screen.saves.rows.is_empty()
    });
    let id = first.saves.rows[0].id.clone();
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves && screen.saves.state == SaveState::Ready
    });
    let backups = home.folders().data.join("save-store/00000000/backups");
    let allow = |mode| fs::set_permissions(&backups, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o500);
    run.handle(Event::Saves(page.saves.request, SaveAction::Restore(id)));
    let waiting = run.until("cleanup pending", |screen| {
        screen.saves.state == SaveState::Failed && screen.saves.notice.as_deref() == Some(WHY)
    });
    assert_eq!(waiting.stage, Stage::Blocked(WHY.to_owned()));
    // On Play the same sentence says what blocks it and where TRY AGAIN is.
    run.handle(Event::Back);
    run.until("Play blocked", |screen| {
        screen.page == Page::Main && screen.stage == Stage::Blocked(WHY.to_owned())
    });
    // Mending the folder and pressing TRY AGAIN finishes the cleanup.
    allow(0o700);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |screen| {
        screen.page == Page::Saves
            && matches!(screen.saves.state, SaveState::Ready | SaveState::Failed)
    });
    if page.saves.state == SaveState::Failed && page.saves.notice.as_deref() == Some(WHY) {
        run.handle(Event::Saves(page.saves.request, SaveAction::Refresh));
    }
    run.until("cleanup finished", |screen| {
        screen.saves.state == SaveState::Ready
            && screen.saves.notice.as_deref() == Some("Saves restored.")
    });
    run.handle(Event::Back);
    run.until("Play unblocked", |screen| {
        screen.page == Page::Main
            && screen.saves.state == SaveState::Ready
            && !matches!(screen.stage, Stage::Blocked(_))
    });
}

/// A desktop portal whose window opens and waits for `release` before answering.
struct HeldPortal {
    release: std::sync::mpsc::Sender<Option<String>>,
    asked: std::sync::mpsc::Receiver<()>,
}

fn held_portal(bus: &crate::chooser::Bus) -> HeldPortal {
    use futures_util::StreamExt;
    use std::collections::HashMap;
    use std::sync::mpsc;
    use std::thread;
    use zbus::connection::Builder;
    use zbus::message::Type;
    use zbus::names::MemberName;
    use zbus::{Connection, ObjectPath, OwnedVariant, Variant};

    let (connection, messages) = zbus::block_on(async {
        let messages = Builder::address(bus.address.as_str())
            .build_message_stream()
            .await
            .expect("connect the held portal");
        let connection = Connection::from(&messages);
        connection
            .request_name("org.freedesktop.portal.Desktop")
            .await
            .expect("the portal's name");
        (connection, messages)
    });
    let (release, release_answers) = mpsc::channel::<Option<String>>();
    let (asked, asked_requests) = mpsc::channel::<()>();
    thread::spawn(move || {
        zbus::block_on(async {
            let mut messages = messages;
            while let Some(message) = messages.next().await {
                let Ok(message) = message else { return };
                let header = message.header();
                let method = header.member().map_or_default(MemberName::as_str);
                if header.message_type() != Type::MethodCall
                    || !matches!(method, "OpenFile" | "SaveFile")
                {
                    continue;
                }
                let (_parent, _title, options): (String, String, HashMap<String, OwnedVariant>) =
                    message
                        .body()
                        .deserialize()
                        .expect("the window's arguments");
                let token = String::try_from(
                    options
                        .get("handle_token")
                        .expect("a handle token")
                        .try_clone()
                        .expect("a copy of the token"),
                )
                .expect("a string token");
                let sender = header.sender().expect("a caller").to_string();
                let handle = format!(
                    "/org/freedesktop/portal/desktop/request/{}/{token}",
                    sender.trim_start_matches(':').replace('.', "_")
                );
                connection
                    .reply(
                        &header,
                        &ObjectPath::try_from(handle.as_str()).expect("a path"),
                    )
                    .await
                    .expect("open the window");
                let _ = asked.send(());
                let answer = release_answers.recv().ok().flatten();
                let (code, results): (u32, HashMap<&str, Variant<'_>>) = match answer {
                    Some(uri) => (0, HashMap::from([("uris", Variant::from(vec![uri]))])),
                    None => (1, HashMap::new()),
                };
                connection
                    .emit_signal(
                        Some(sender.as_str()),
                        handle.as_str(),
                        "org.freedesktop.portal.Request",
                        "Response",
                        &(code, results),
                    )
                    .await
                    .expect("send the answer");
            }
        });
    });
    HeldPortal {
        release,
        asked: asked_requests,
    }
}

#[test]
fn a_pending_chooser_keeps_the_list_and_other_clicks_until_its_answer() {
    use sixstar::ui::Portal;

    let home = Home::new("sets-pending-chooser");
    let _folder = with_progress(&home);
    let bus = crate::chooser::Bus::start(&home.root);
    let portal = held_portal(&bus);
    let out = home.root.join("out.zip");
    let mut setup = parts();
    setup.portal = Portal::at(bus.address.clone());
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    let rows = page.saves.rows.len();
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Export(SetTarget::Shared),
    ));
    portal
        .asked
        .recv_timeout(Duration::from_secs(10))
        .expect("the chooser opened");

    // A look at the window while the dialog is open starts no second job.
    let lock = lock_game(&home);
    run.launcher.came_to_front();
    let quiet = run.during(Duration::from_millis(300));
    assert!(
        quiet.iter().all(|s| s.saves.state == SaveState::Ready
            && s.saves.notice.is_none()
            && s.saves.rows.len() == rows),
        "{quiet:?}"
    );
    drop(lock);

    // A legacy control pressed while the chooser is open is refused, not started.
    run.handle(Event::Saves(page.saves.request, SaveAction::Backup));
    let refused = run.until("the refusal", |s| {
        s.saves.notice.as_deref() == Some("The file window hasn't answered yet.")
    });
    assert!(refused.saves.choosing);
    assert_eq!(refused.saves.state, SaveState::Ready);
    assert_eq!(refused.saves.rows.len(), rows);

    // The chosen path then starts one export job and keeps its answer.
    drop(
        portal
            .release
            .send(Some(format!("file://{}", out.display()))),
    );
    let done = run.until("the export done", |s| {
        s.saves.state == SaveState::Ready
            && s.saves
                .sets
                .iter()
                .any(|set| set.title == "Shared saves" && set.done == "Exported to ~/out.zip.")
    });
    assert!(out.exists());
    assert_eq!(done.saves.rows.len(), rows, "the refused backup ran");
    assert!(
        done.saves.sets.iter().all(|set| set.problem.is_empty()),
        "{:?}",
        done.saves.sets
    );
    assert!(done.saves.notice.is_none(), "{:?}", done.saves.notice);
}

/// A desktop portal can take the call and never answer it. The person gives the window up on
/// Saves, or leaves the page: backups and the game go on, and an answer that comes after all
/// writes nothing.
#[test]
fn a_file_window_that_never_answers_blocks_neither_saves_nor_play() {
    use sixstar::ui::Portal;

    let home = Home::new("sets-silent-window");
    let _folder = with_progress(&home);
    let starts = home.root.join("starts");
    say(
        &home,
        "stand-in.sh",
        &format!(
            "echo start >> '{}'\necho '[larp exited with code 0]'",
            starts.display()
        ),
    );
    let bus = crate::chooser::Bus::start(&home.root);
    let portal = held_portal(&bus);
    let out = home.root.join("out.zip");
    let mut setup = parts();
    setup.portal = Portal::at(bus.address.clone());
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    let export = SaveAction::Export(SetTarget::Shared);
    run.handle(Event::Saves(page.saves.request, export.clone()));
    portal
        .asked
        .recv_timeout(Duration::from_secs(10))
        .expect("the window was asked for");
    let waiting = run.until("the wait for the window", |s| s.saves.choosing);
    run.handle(Event::Saves(
        waiting.saves.request,
        SaveAction::CancelChoosing,
    ));
    let given_up = run.until("the wait given up", |s| !s.saves.choosing);
    run.handle(Event::Saves(given_up.saves.request, SaveAction::Backup));
    let backed_up = run.until("a backup", |s| {
        s.saves.state == SaveState::Ready && s.saves.rows.len() == 1
    });

    run.handle(Event::Saves(backed_up.saves.request, export));
    run.until("the wait for the next window", |s| s.saves.choosing);
    let late = |out: &std::path::Path| {
        portal
            .release
            .send(Some(format!("file://{}", out.display())))
            .expect("the portal still runs");
    };
    late(&out);
    portal
        .asked
        .recv_timeout(Duration::from_secs(10))
        .expect("the next window was asked for");
    let waited = run.during(Duration::from_millis(500));
    assert!(
        waited.iter().all(|s| s.saves.choosing),
        "the window given up on answered for the next one"
    );
    assert!(!out.exists(), "a window given up on still exported");
    run.handle(Event::Back);
    run.until("Play", |s| {
        s.page == Page::Main && s.stage == Stage::Ready && !s.saves.choosing
    });
    run.handle(Event::Play);
    run.until("the game ended", |s| {
        matches!(s.stage, Stage::Closed | Stage::Stopped)
    });
    assert!(starts.exists(), "the game never started");

    run.handle(Event::OpenSaves);
    run.until("Saves again", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    late(&out);
    run.during(Duration::from_millis(500));
    assert!(!out.exists(), "a window of a page that was left exported");
}

/// The window for the game's folder can stay unanswered as well. Play starts the game that is
/// shown, the next chooser opens, and an answer that comes after all changes nothing. Takes over a
/// second: it waits to see that a late answer brings no other folder.
#[test]
fn a_chooser_that_never_answers_blocks_neither_play_nor_the_next_one() {
    use sixstar::ui::Portal;

    let home = Home::new("silent-chooser");
    let settings = picked(&home);
    keep(&home, &settings);
    let starts = home.root.join("starts");
    say(
        &home,
        "stand-in.sh",
        &format!(
            "echo start >> '{}'\necho '[larp exited with code 0]'",
            starts.display()
        ),
    );
    let other = home.game_folder("other-game");
    let other_exe = home.exe("other-game/game.exe");
    let bus = crate::chooser::Bus::start(&home.root);
    let portal = held_portal(&bus);
    let opened = |what: &str| {
        portal
            .asked
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|error| panic!("{what}: {error}"));
    };
    let answer = |path: &std::path::Path| {
        portal
            .release
            .send(Some(format!("file://{}", path.display())))
            .expect("the portal still runs");
    };
    let mut setup = parts();
    setup.portal = Portal::at(bus.address.clone());
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    let shown = ready(&mut run).folder;

    run.handle(Event::ChooseFolder);
    opened("the window for the folder");
    run.handle(Event::Play);
    run.until("the game ended", |s| s.stage == Stage::Closed);
    assert!(starts.exists(), "the game never started");
    answer(&other);
    let after = run.during(Duration::from_millis(500));
    assert!(
        after.iter().all(|s| s.folder == shown),
        "an answer after Play changed the folder: {after:?}"
    );

    run.handle(Event::ChooseFolder);
    opened("the window for the folder again");
    run.handle(Event::ChooseExe);
    // This portal shows one window at a time: the late answer lets the next one open.
    answer(&other);
    opened("the window for the exe");
    let waited = run.during(Duration::from_millis(500));
    assert!(
        waited.iter().all(|s| s.folder == shown),
        "a window given up on changed the folder: {waited:?}"
    );
    assert_eq!(home.settings().game_folder, settings.game_folder);
    answer(&other_exe);
    run.until(
        "the other exe",
        |s| matches!(&s.exe, sixstar::ui::Slot::Filled { path, .. } if *path == other_exe),
    );
}

/// Whatever gives the wait for a window of the desktop up closes that window: the button pressed
/// again, another chooser, a cancel, a page that is left, and Play. No press is held up by a window
/// that has not answered.
#[test]
fn a_window_of_the_desktop_closes_with_the_wait_for_it() {
    use sixstar::ui::{ModAction, Portal};

    let home = Home::new("windows-close");
    let _folder = with_progress(&home);
    say(&home, "stand-in.sh", "echo '[larp exited with code 0]'");
    let bus = crate::chooser::Bus::start(&home.root);
    let desktop = crate::chooser::Desktop::on(&bus, false);
    let mut setup = parts();
    setup.portal = Portal::at(bus.address.clone());
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);

    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    let request = page.saves.request;
    let export = SaveAction::Export(SetTarget::Shared);
    run.handle(Event::Saves(request, export.clone()));
    desktop.until("an export", 1, 1);
    run.handle(Event::Saves(request, export));
    desktop.until("the export again", 2, 1);
    run.handle(Event::Saves(request, SaveAction::Import));
    desktop.until("an import", 3, 1);
    run.handle(Event::Saves(request, SaveAction::CancelChoosing));
    desktop.until("the cancel", 3, 0);
    run.handle(Event::Saves(request, SaveAction::Import));
    desktop.until("the import again", 4, 1);
    run.handle(Event::Back);
    desktop.until("Saves left", 4, 0);

    run.handle(Event::OpenMods);
    run.until("Mods", |s| s.page == Page::Mods);
    run.handle(Event::Mod(ModAction::ChooseFile(1)));
    desktop.until("a mod", 5, 1);
    let waits = run.until("the wait for a mod", |s| s.mods.request == Some(1));
    assert!(waits.mods.choosing, "ADD MOD is off while its window waits");
    run.handle(Event::Mod(ModAction::Discard(1)));
    run.handle(Event::Mod(ModAction::ChooseFile(2)));
    desktop.until("a mod again", 6, 1);
    run.handle(Event::Back);
    desktop.until("Mods left", 6, 0);

    run.until("Play", |s| s.page == Page::Main && s.stage == Stage::Ready);
    run.handle(Event::ChooseFolder);
    desktop.until("the folder", 7, 1);
    run.handle(Event::Play);
    desktop.until("Play", 7, 0);
    run.until("the game ended", |s| s.stage == Stage::Closed);
}

/// The desktop's window asks about a file that lies there when it opens. Another program puts one
/// there after that: only the page can ask about it.
#[test]
fn a_file_that_appears_behind_the_open_save_window_is_asked_about() {
    use sixstar::ui::Portal;

    let home = Home::new("sets-appears");
    let _folder = with_progress(&home);
    let bus = crate::chooser::Bus::start(&home.root);
    let portal = held_portal(&bus);
    let out = home.root.join("out.zip");
    let mut setup = parts();
    setup.portal = Portal::at(bus.address.clone());
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Export(SetTarget::Shared),
    ));
    portal
        .asked
        .recv_timeout(Duration::from_secs(10))
        .expect("the window was asked for");
    fs::write(&out, b"another program's").unwrap();
    portal
        .release
        .send(Some(format!("file://{}", out.display())))
        .expect("the portal still runs");
    let answered = run.until("an answer", |s| {
        s.saves.question.is_some() || s.saves.sets.iter().any(|set| !set.done.is_empty())
    });
    assert_eq!(fs::read(&out).unwrap(), b"another program's");
    let question = answered.saves.question.expect("the replace question");
    assert!(
        question.text.starts_with("Replace ~/out.zip?"),
        "{question:?}"
    );

    // It is written once more while the question stands: the answer was about the one before.
    fs::write(&out, b"newer").unwrap();
    run.handle(Event::Saves(
        answered.saves.request,
        SaveAction::Answer(true),
    ));
    run.until("the export under way", |s| {
        s.saves.state == SaveState::Working
    });
    let again = run.until("an answer again", |s| {
        s.saves.question.is_some() || s.saves.sets.iter().any(|set| !set.done.is_empty())
    });
    assert_eq!(fs::read(&out).unwrap(), b"newer");
    assert!(again.saves.question.is_some());
    run.handle(Event::Saves(again.saves.request, SaveAction::Answer(true)));
    run.until("the export done", |s| {
        s.saves
            .sets
            .iter()
            .any(|set| set.done == "Exported to ~/out.zip.")
    });
    zip::ZipArchive::new(fs::File::open(&out).unwrap()).expect("a zip");
}

/// The act is done, and only the look at the saves after it fails, as when another start takes
/// the game's lock in between. A person told that a copy failed makes a second one.
#[test]
fn an_act_that_worked_is_not_told_as_failed_when_the_look_after_it_fails() {
    const WHY: &str = "Remove links and special files from the save folder first.";
    let home = Home::new("sets-blind-look");
    let _folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let mut page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    let own = home.folders().data.join("save-store/00000000/sets");
    let live = home.folders().data.join("game/data/00000000/saves/slot");
    let out = home.root.join("out.zip");
    run.handle(Event::Saves(page.saves.request, SaveAction::Backup));
    page = run.until("a backup", |s| {
        s.saves.state == SaveState::Ready && s.saves.rows.len() == 1
    });
    let backup = page.saves.rows[0].id.clone();
    let mut act = |page: &Screen, action: SaveAction| {
        fs::write(&own, b"no folder").unwrap();
        run.handle(Event::Saves(page.saves.request, action));
        let asked = run.until("the act or its question", |s| {
            s.saves.question.is_some()
                || s.saves.typing.is_some()
                || s.saves.state == SaveState::Failed
        });
        let done = if asked.saves.typing.is_some() {
            run.handle(Event::Saves(
                asked.saves.request,
                SaveAction::ExportPath(out.display().to_string()),
            ));
            run.until("the look failed", |s| s.saves.state == SaveState::Failed)
        } else if asked.saves.question.is_some() {
            run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
            run.until("the look failed", |s| s.saves.state == SaveState::Failed)
        } else {
            asked
        };
        assert!(
            done.saves.sets.iter().all(|set| set.problem.is_empty()),
            "{:?}",
            done.saves.sets
        );
        fs::remove_file(&own).unwrap();
        run.handle(Event::Saves(done.saves.request, SaveAction::Refresh));
        let mended = run.until("the list read again", |s| s.saves.state == SaveState::Ready);
        (done.saves, mended)
    };
    let titles = |saves: &SavesPage| -> Vec<String> {
        saves.sets.iter().map(|set| set.title.clone()).collect()
    };

    let (copied, page) = act(&page, SaveAction::Copy(SetTarget::Shared));
    assert_eq!(titles(&copied), ["Shared saves", "Shared saves copy"]);
    assert_eq!(copied.notice.as_deref(), Some(WHY));
    assert_eq!(titles(&page.saves), titles(&copied));

    let (exported, page) = act(&page, SaveAction::Export(SetTarget::Shared));
    assert!(out.exists());
    assert_eq!(exported.sets[0].done, "Exported to ~/out.zip.");

    fs::write(&live, b"played on").unwrap();
    let copy = named_target(&page.saves.sets[1].receipt);
    let (used, page) = act(&page, SaveAction::Use(copy));
    assert_eq!(fs::read(&live).unwrap(), b"old");
    assert_eq!(titles(&used), ["Shared saves"]);
    assert_eq!(
        used.notice,
        Some(format!("Save set in use. {WHY}")),
        "the page does not say that the set is in play"
    );

    fs::write(&live, b"played on").unwrap();
    let (restored, page) = act(&page, SaveAction::Restore(backup.clone()));
    assert_eq!(fs::read(&live).unwrap(), b"old");
    assert_eq!(restored.notice, Some(format!("Saves restored. {WHY}")));

    let (deleted, _) = act(&page, SaveAction::Delete(SetTarget::Backup(backup.clone())));
    assert!(deleted.rows.iter().all(|row| row.id != backup));
}

#[test]
fn a_failed_legacy_action_settles_the_page_while_the_typed_export_box_stays() {
    let home = Home::new("sets-typed-failure");
    let _folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(page.saves.request, SaveAction::Backup));
    let backed = run.until("a backup", |s| s.saves.rows.len() == 1);
    let backup_id = backed.saves.rows[0].id.clone();
    run.handle(Event::Saves(
        backed.saves.request,
        SaveAction::Export(SetTarget::Shared),
    ));
    let typing = run.until("the export path box", |s| {
        s.saves.typing.as_ref().is_some_and(|typed| typed.export)
    });
    let backups = home.folders().data.join("save-store/00000000/backups");
    let folder = fs::read_dir(&backups)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::remove_file(folder.join("files/saves/slot")).unwrap();
    run.handle(Event::Saves(
        typing.saves.request,
        SaveAction::Restore(backup_id),
    ));
    let settled = run.until("the page settled with the path box open", |s| {
        s.saves.state == SaveState::Ready
            && s.saves.typing.as_ref().is_some_and(|typed| typed.export)
            && s.saves
                .notice
                .as_deref()
                .is_some_and(|why| why.contains("backup"))
    });
    assert!(!settled.saves.reading);
    assert!(
        settled
            .saves
            .sets
            .iter()
            .any(|set| set.title == "Shared saves")
    );
    run.handle(Event::Saves(
        settled.saves.request,
        SaveAction::CancelTyping,
    ));
    run.until("the path box closes", |s| s.saves.typing.is_none());
}

#[test]
fn a_typed_export_that_exists_asks_before_replacing() {
    let home = Home::new("sets-replace-ask");
    let _folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    let out = home.root.join("out.zip");
    fs::write(&out, b"old").unwrap();
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Export(SetTarget::Shared),
    ));
    let typing = run.until("the export path box", |s| {
        s.saves.typing.as_ref().is_some_and(|typed| typed.export)
    });
    run.handle(Event::Saves(
        typing.saves.request,
        SaveAction::ExportPath(out.display().to_string()),
    ));
    let asked = run.until("the replace question", |s| s.saves.question.is_some());
    let question = asked.saves.question.clone().expect("the question");
    assert!(question.text.contains("~/out.zip"), "{}", question.text);
    assert!(question.text.contains("Replace"), "{}", question.text);
    assert_eq!(question.risky_text, "REPLACE");
    assert_eq!(question.risky_name, "Replace");
    assert_eq!(question.card, "shared");
    assert!(asked.saves.typing.is_none());
    assert_eq!(fs::read(&out).unwrap(), b"old");
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(false)));
    let kept = run.until("the replace question cancelled", |s| {
        s.saves.question.is_none() && s.saves.state == SaveState::Ready
    });
    assert_eq!(fs::read(&out).unwrap(), b"old");
    assert!(
        kept.saves
            .sets
            .iter()
            .all(|set| set.done.is_empty() && set.problem.is_empty())
    );
    run.handle(Event::Saves(
        kept.saves.request,
        SaveAction::Export(SetTarget::Shared),
    ));
    let typing = run.until("the export path box again", |s| {
        s.saves.typing.as_ref().is_some_and(|typed| typed.export)
    });
    run.handle(Event::Saves(
        typing.saves.request,
        SaveAction::ExportPath(out.display().to_string()),
    ));
    let asked = run.until("the replace question again", |s| s.saves.question.is_some());
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    let replaced = run.until("the export done", |s| {
        s.saves.state == SaveState::Ready
            && s.saves
                .sets
                .iter()
                .any(|set| set.done == "Exported to ~/out.zip.")
    });
    assert!(replaced.saves.question.is_none());
    let bytes = fs::read(&out).unwrap();
    assert_ne!(bytes, b"old");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a zip");
    archive.by_name("sixstar-saves.json").expect("the record");
}

#[test]
fn a_blank_or_invisible_name_keeps_the_name_box_open() {
    let home = Home::new("sets-blank-names");
    let _folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Copy(SetTarget::Shared),
    ));
    let copied = run.until("a copy", |s| s.saves.sets.iter().any(|set| set.naming == 1));
    let card = copied
        .saves
        .sets
        .iter()
        .find(|set| set.naming == 1)
        .cloned()
        .expect("the copy");
    for blank in ["   ", "\u{200b}\u{200d}"] {
        run.handle(Event::Saves(
            copied.saves.request,
            SaveAction::Rename(named_target(&card.receipt), blank.into()),
        ));
        let refused = run.until("a blank name refused", |s| {
            s.saves.sets.iter().any(|set| {
                set.receipt == card.receipt
                    && set.naming == 1
                    && set.rename_problem.contains("Enter a name")
            })
        });
        run.handle(Event::Saves(
            refused.saves.request,
            SaveAction::NameEdited(named_target(&card.receipt)),
        ));
        let cleared = run.until("the refusal cleared", |s| {
            s.saves.sets.iter().any(|set| {
                set.receipt == card.receipt && set.naming == 1 && set.rename_problem.is_empty()
            })
        });
        assert_eq!(
            cleared
                .saves
                .sets
                .iter()
                .find(|set| set.receipt == card.receipt)
                .map(|set| set.naming),
            Some(1)
        );
    }
    run.handle(Event::Saves(
        copied.saves.request,
        SaveAction::Rename(named_target(&card.receipt), "Run A".into()),
    ));
    let named = run.until("the set renamed", |s| {
        s.saves
            .sets
            .iter()
            .any(|set| set.title == "Run A" && set.naming == 0)
    });
    let run_a = named
        .saves
        .sets
        .iter()
        .find(|set| set.title == "Run A")
        .cloned()
        .expect("Run A");
    run.handle(Event::Saves(
        named.saves.request,
        SaveAction::RenameStart(named_target(&run_a.receipt)),
    ));
    let renaming = run.until("the rename box", |s| {
        s.saves
            .sets
            .iter()
            .any(|set| set.title == "Run A" && set.naming == 2)
    });
    run.handle(Event::Saves(
        renaming.saves.request,
        SaveAction::Rename(named_target(&run_a.receipt), "\u{200b}".into()),
    ));
    let refused = run.until("the invisible rename refused", |s| {
        s.saves.sets.iter().any(|set| {
            set.title == "Run A" && set.naming == 2 && set.rename_problem.contains("Enter a name")
        })
    });
    assert!(refused.saves.sets.iter().any(|set| set.title == "Run A"));
}

#[test]
fn export_and_import_refusals_name_the_paths_they_failed_at() {
    let home = Home::new("sets-path-refusals");
    let _folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    let folder = home.root.join("taken");
    fs::create_dir_all(&folder).unwrap();
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Export(SetTarget::Shared),
    ));
    let typing = run.until("the export box", |s| {
        s.saves.typing.as_ref().is_some_and(|typed| typed.export)
    });
    run.handle(Event::Saves(
        typing.saves.request,
        SaveAction::ExportPath(folder.display().to_string()),
    ));
    let refused = run.until("the folder refusal", |s| {
        s.saves.state == SaveState::Ready
            && s.saves.sets.iter().any(|set| {
                set.key == "shared"
                    && set.problem.contains("is a folder")
                    && set.problem.contains("~/taken")
            })
    });
    assert!(
        refused
            .saves
            .sets
            .iter()
            .all(|set| !set.problem.contains("save files")),
        "{:?}",
        refused.saves.sets
    );
    let absent = home.root.join("absent/out.zip");
    run.handle(Event::Saves(
        refused.saves.request,
        SaveAction::Export(SetTarget::Shared),
    ));
    let typing = run.until("the export box again", |s| {
        s.saves.typing.as_ref().is_some_and(|typed| typed.export)
    });
    run.handle(Event::Saves(
        typing.saves.request,
        SaveAction::ExportPath(absent.display().to_string()),
    ));
    let missing = run.until("the missing folder refusal", |s| {
        s.saves.state == SaveState::Ready
            && s.saves.sets.iter().any(|set| {
                set.key == "shared"
                    && set.problem.contains("~/absent")
                    && set.problem.contains("wasn't found")
            })
    });
    let nowhere = home.root.join("nowhere.zip");
    run.handle(Event::Saves(missing.saves.request, SaveAction::Import));
    let typing = run.until("the import box", |s| {
        s.saves.typing.as_ref().is_some_and(|typed| !typed.export)
    });
    run.handle(Event::Saves(
        typing.saves.request,
        SaveAction::ImportPath(nowhere.display().to_string()),
    ));
    let refused = run.until("the import missing refusal", |s| {
        s.saves.state == SaveState::Ready && s.saves.set_problem.contains("~/nowhere.zip")
    });
    assert!(
        !refused.saves.set_problem.contains("save-store"),
        "{}",
        refused.saves.set_problem
    );
    assert!(
        !refused.saves.set_problem.contains("Couldn't access"),
        "{}",
        refused.saves.set_problem
    );
}

#[test]
fn a_changed_named_set_names_its_own_files_not_a_backup() {
    let home = Home::new("sets-integrity-name");
    let _folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Copy(SetTarget::Shared),
    ));
    let copied = run.until("a copy", |s| s.saves.sets.iter().any(|set| set.naming == 1));
    let card = copied
        .saves
        .sets
        .iter()
        .find(|set| set.naming == 1)
        .cloned()
        .expect("the copy");
    run.handle(Event::Saves(
        copied.saves.request,
        SaveAction::CancelNaming(named_target(&card.receipt)),
    ));
    let kept = run.until("the copy named", |s| {
        s.saves
            .sets
            .iter()
            .any(|set| set.receipt == card.receipt && set.naming == 0)
    });
    let number = card.key.strip_prefix("named:").expect("named key");
    fs::write(
        home.folders().data.join(format!(
            "save-store/00000000/named/{number}/files/saves/slot"
        )),
        b"changed",
    )
    .unwrap();
    run.handle(Event::Saves(
        kept.saves.request,
        SaveAction::Copy(named_target(&card.receipt)),
    ));
    let refused = run.until("the changed set refused", |s| {
        s.saves.state == SaveState::Ready
            && s.saves
                .sets
                .iter()
                .any(|set| set.receipt == card.receipt && set.problem.contains("match its record"))
    });
    assert!(
        refused
            .saves
            .sets
            .iter()
            .all(|set| !set.problem.contains("backup")),
        "{:?}",
        refused.saves.sets
    );
}

#[test]
fn a_link_in_the_set_in_play_is_named_by_a_use() {
    use std::os::unix::fs::symlink;

    let home = Home::new("sets-use-dest-link");
    let _folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(
        page.saves.request,
        SaveAction::Copy(SetTarget::Shared),
    ));
    let copied = run.until("a copy", |s| s.saves.sets.iter().any(|set| set.naming == 1));
    let card = copied
        .saves
        .sets
        .iter()
        .find(|set| set.naming == 1)
        .cloned()
        .expect("the copy");
    run.handle(Event::Saves(
        copied.saves.request,
        SaveAction::CancelNaming(named_target(&card.receipt)),
    ));
    let kept = run.until("the copy named", |s| {
        s.saves
            .sets
            .iter()
            .any(|set| set.receipt == card.receipt && set.naming == 0)
    });
    symlink(
        "/nowhere",
        home.folders().data.join("game/data/00000000/saves/link"),
    )
    .unwrap();
    run.handle(Event::Saves(
        kept.saves.request,
        SaveAction::Use(named_target(&card.receipt)),
    ));
    let asked = run.until("the use question", |s| s.saves.question.is_some());
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    let refused = run.until("the use refused by the set in play", |s| {
        s.saves.sets.iter().any(|set| {
            set.receipt == card.receipt
                && set.problem.contains("Remove links")
                && set.problem.contains("game/data/00000000")
        })
    });
    assert!(
        refused
            .saves
            .sets
            .iter()
            .all(|set| !set.problem.contains("named/")),
        "{:?}",
        refused
            .saves
            .sets
            .iter()
            .map(|set| set.problem.as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_own_sets_export_keeps_the_host_and_owner_on_screen_only() {
    use crate::chooser::{Answer, Bus, portal};
    use sixstar::engine::builds;
    use sixstar::ui::Portal;

    const LINK: &str = "https://forge.invalid/maker/larp";
    const LABEL: &str = "larp (forge.invalid/maker)";
    let home = Home::new("sets-own-export-name");
    let slot = home.folders().data.join("game/data/00000000/saves/slot");
    fs::create_dir_all(slot.parent().unwrap()).unwrap();
    fs::write(&slot, b"progress").unwrap();
    let build = builds::larp_build(LINK).expect("the link's build");
    let source = builds::Source::of(&build);
    let folder = home
        .folders()
        .data
        .join("tools")
        .join(format!("maker-{}", source.key()));
    let version = folder.join("v1.0.0");
    fs::create_dir_all(version.join("files/bin")).unwrap();
    fs::write(version.join("files/bin/larp.exe"), b"MZ").unwrap();
    fs::write(
        version.join("record.json"),
        serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": [],
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        folder.join(".installed.json"),
        serde_json::json!({
            "source": source,
            "version": "v1.0.0",
            "published": 1,
            "fraction": "",
            "alternate": false,
            "sha256": "0".repeat(64),
        })
        .to_string(),
    )
    .unwrap();
    let mut settings = picked(&home);
    settings.own_builds.add(LINK, true);
    settings.own_builds.set_program(&build.id, "bin/larp.exe");
    settings.build = Some(build.id.clone());
    keep(&home, &settings);
    let bus = Bus::start(&home.root);
    let out = home.root.join("out.zip");
    let uri = format!("file://{}", out.display());
    let asked = portal(&bus, Answer::Chosen(uri));
    let mut setup = parts();
    setup.portal = Portal::at(bus.address.clone());
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let linked = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready && s.saves.build == LABEL
    });
    run.handle(Event::Saves(
        linked.saves.request,
        SaveAction::Private(true),
    ));
    let own_title = format!("{LABEL} saves");
    let private = run.until("the link larp's own set", |s| {
        s.saves.state == SaveState::Ready
            && s.saves.private
            && s.saves
                .sets
                .iter()
                .any(|set| set.title == own_title && set.in_play)
    });
    let own = private
        .saves
        .sets
        .iter()
        .find(|set| set.title == own_title)
        .cloned()
        .expect("the own card");
    let build = builds::larp_build(LINK).expect("the link's build");
    let link_id = build.id;
    let identity = own
        .receipt
        .strip_prefix(&format!("own:{link_id}:"))
        .expect("the own receipt")
        .to_owned();
    let target = SetTarget::Own {
        build: link_id,
        identity,
    };
    run.handle(Event::Saves(
        private.saves.request,
        SaveAction::Export(target),
    ));
    assert_eq!(
        asked.recv().expect("the save window was asked"),
        crate::chooser::Asked {
            method: "SaveFile".to_owned(),
            title: "Export save set".to_owned(),
            directory: false,
            current_folder: None,
            current_name: Some("sixstar-saves-larp saves-2026-12-22.zip".to_owned()),
            filters: crate::chooser::filters("Archives", "zip"),
        }
    );
    let exported = run.until("the own set exported", |s| {
        s.saves.state == SaveState::Ready
            && s.saves
                .sets
                .iter()
                .any(|set| set.title == own_title && set.done == "Exported to ~/out.zip.")
    });
    assert!(exported.saves.sets.iter().any(|set| set.title == own_title));
    let mut archive = zip::ZipArchive::new(fs::File::open(&out).expect("the zip")).expect("a zip");
    let mut record = String::new();
    std::io::Read::read_to_string(
        &mut archive.by_name("sixstar-saves.json").expect("the record"),
        &mut record,
    )
    .expect("read the record");
    let record: serde_json::Value = serde_json::from_str(&record).expect("record JSON");
    assert_eq!(record["name"], "larp saves");
    assert!(!record.to_string().contains("forge.invalid"), "{record}");
    assert!(!record.to_string().contains("maker"), "{record}");
}

#[test]
fn a_failed_ended_choice_save_shows_the_real_settings_and_refreshes() {
    let home = Home::new("sets-ended-save-fails");
    let _folder = with_progress(&home);
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.handle(Event::OpenSaves);
    let page = run.until("Saves", |s| {
        s.page == Page::Saves && s.saves.state == SaveState::Ready
    });
    run.handle(Event::Saves(page.saves.request, SaveAction::Private(true)));
    let private = run.until("separate saves", |s| {
        s.saves.state == SaveState::Ready
            && s.saves.private
            && s.saves
                .sets
                .iter()
                .any(|set| set.title == "larp (official) saves" && set.in_play)
    });
    let own = private
        .saves
        .sets
        .iter()
        .find(|set| set.title == "larp (official) saves")
        .cloned()
        .expect("the own card");
    let identity = own
        .receipt
        .strip_prefix("own::")
        .expect("the official own receipt")
        .to_owned();
    let target = SetTarget::Own {
        build: String::new(),
        identity,
    };
    // A save gives a folder it owns its rights back, but cannot write over a full folder.
    let in_the_way = home.folders().config.join("settings.json.tmp");
    fs::create_dir_all(in_the_way.join("full")).unwrap();
    run.handle(Event::Saves(
        private.saves.request,
        SaveAction::Delete(target),
    ));
    let asked = run.until("the delete question", |s| s.saves.question.is_some());
    run.handle(Event::Saves(asked.saves.request, SaveAction::Answer(true)));
    let failed = run.until("the page shows the real settings", |s| {
        s.saves.state == SaveState::Missing
            && s.saves
                .notice
                .as_deref()
                .is_some_and(|why| why.contains("save this choice"))
    });
    fs::remove_dir_all(in_the_way).unwrap();
    let shared = failed
        .saves
        .sets
        .iter()
        .find(|set| set.key == "shared")
        .cloned()
        .expect("the shared card");
    assert!(!shared.in_play, "{:?}", failed.saves.sets);
    assert!(
        failed
            .saves
            .sets
            .iter()
            .all(|set| set.title != "larp (official) saves")
    );
}
