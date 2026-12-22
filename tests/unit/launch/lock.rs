//! What another launcher learns of a data folder: nobody, a setup or a game, asked as a second
//! window or `--play` asks.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use super::{FILE, GameLock, Holder, PLAYING, SETUP, holder, is_running, mark_setup};
use crate::engine::state::{DataFolder, Folders, State};

const DATA: &str = "SIXSTAR_TEST_LOCKED_DATA";
const KIND: &str = "SIXSTAR_TEST_LOCK_KIND";
const LONGEST: Duration = Duration::from_secs(20);

fn state(root: &Path) -> State {
    let game = root.join("game");
    fs::create_dir_all(&game).unwrap();
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("data"),
    })
    .unwrap();
    state.settings_mut().game_exe = Some(game.join("start.exe"));
    state.settings_mut().game_folder = Some(game);
    state
}

fn names(folder: &Path) -> Vec<PathBuf> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    names.sort();
    names
}

/// A process that another test forks holds a copy of a lock's file until it runs its own program.
fn becomes(data: &Path, expected: Option<Holder>) {
    let start = Instant::now();
    while holder(data).unwrap() != expected {
        assert!(start.elapsed() < LONGEST, "never {expected:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// The steps of one Play in the order it takes them, down to the folder's last copy.
#[test]
fn a_play_is_a_setup_until_its_game_starts_and_never_nothing_in_between() {
    let root = tempfile::tempdir().unwrap();
    let mut state = state(root.path());
    let judged: DataFolder = state.judge().unwrap();
    let data = judged.path().to_owned();
    let before = names(&data);
    assert_eq!(holder(&data).unwrap(), None);
    assert_eq!(names(&data), before, "asking writes nothing");

    let play = judged.clone();
    drop(judged);
    play.mark_setup().unwrap();
    assert_eq!(holder(&data).unwrap(), Some(Holder::Setup));
    let setup = GameLock::take(&data).unwrap().expect("nobody else has it");
    assert_eq!(holder(&data).unwrap(), Some(Holder::Setup));
    drop(setup);
    assert_eq!(holder(&data).unwrap(), Some(Holder::Setup), "between");
    let game = GameLock::take_for_game(&data).unwrap().expect("free again");
    assert_eq!(holder(&data).unwrap(), Some(Holder::Game));
    assert!(is_running(&data).unwrap());
    assert!(GameLock::take_for_game(&data).unwrap().is_none());
    assert_eq!(holder(&data).unwrap(), Some(Holder::Game));
    drop(game);
    becomes(&data, Some(Holder::Setup));

    // A second judgement for the next Play, while the first one's last copy still goes.
    let next = state.judge().unwrap();
    next.mark_setup().unwrap();
    drop(play);
    assert_eq!(holder(&data).unwrap(), Some(Holder::Setup));
    drop(next);
    becomes(&data, None);
    assert!(!is_running(&data).unwrap());
}

#[test]
fn a_change_of_the_mods_or_the_saves_is_no_game_where_a_setup_was() {
    let root = tempfile::tempdir().unwrap();
    let data = &fs::canonicalize(root.path()).unwrap();
    // Without the two new files whoever holds the game's lock is a game, as before them.
    let lock = GameLock::take(data).unwrap().unwrap();
    assert_eq!(names(data), [data.join(FILE)]);
    assert_eq!(holder(data).unwrap(), Some(Holder::Game));
    drop(lock);
    becomes(data, None);

    drop(mark_setup(data).unwrap().unwrap());
    becomes(data, None);
    let lock = GameLock::take(data).unwrap().unwrap();
    assert_eq!(holder(data).unwrap(), Some(Holder::Setup));
    drop(lock);
    becomes(data, None);
    let mut expected = [FILE, PLAYING, SETUP].map(|name| data.join(name));
    expected.sort();
    assert_eq!(names(data), expected);
    assert_eq!(holder(&data.join("not made yet")).unwrap(), None);
}

#[cfg(unix)]
#[test]
fn an_alias_of_the_data_folder_gives_the_same_answers() {
    let root = tempfile::tempdir().unwrap();
    let data = fs::canonicalize(root.path()).unwrap().join("data");
    fs::create_dir_all(&data).unwrap();
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(&data, &alias).unwrap();
    let mark = mark_setup(&data).unwrap().unwrap();
    assert_eq!(holder(&alias).unwrap(), Some(Holder::Setup));
    let game = GameLock::take_for_game(&data).unwrap().unwrap();
    assert_eq!(holder(&alias).unwrap(), Some(Holder::Game));
    drop((mark, game));
    becomes(&alias, None);
}

#[test]
#[ignore = "the launcher that the next test starts and kills"]
fn holds_until_it_is_killed() {
    let data = PathBuf::from(env::var_os(DATA).expect("only a test starts this"));
    let mark = mark_setup(&data).unwrap().unwrap();
    let game = (env::var_os(KIND).unwrap() == "game")
        .then(|| GameLock::take_for_game(&data).unwrap().unwrap());
    fs::write(data.join("held"), "").unwrap();
    thread::sleep(LONGEST);
    drop((mark, game));
}

#[test]
fn a_launcher_that_was_killed_holds_nothing() {
    for (kind, expected) in [("setup", Holder::Setup), ("game", Holder::Game)] {
        let root = tempfile::tempdir().unwrap();
        let data = &fs::canonicalize(root.path()).unwrap();
        let mut launcher = Command::new(env::current_exe().unwrap())
            .args([
                "engine::launch::lock::tests::holds_until_it_is_killed",
                "--exact",
                "--ignored",
            ])
            .env(DATA, data)
            .env(KIND, kind)
            .spawn()
            .unwrap();
        let start = Instant::now();
        while !data.join("held").exists() && start.elapsed() < LONGEST {
            thread::sleep(Duration::from_millis(10));
        }
        let held = holder(data);
        launcher.kill().unwrap();
        launcher.wait().unwrap();
        assert_eq!(held.unwrap(), Some(expected), "{kind}");
        becomes(data, None);
    }
}
