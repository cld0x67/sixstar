//! A pick runs the search beside the window and fills the other slot (C1-b).

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sixstar::engine::find::{self, Cancel, FolderAnswer, Stop};
use sixstar::ui::{Access, Event, Match, Origin, Slot, Stage, Which};

use crate::{FakeCheck, Home, Run, Setup};

fn filled(path: &Path, origin: Origin) -> Slot {
    Slot::Filled {
        path: path.to_owned(),
        origin,
    }
}

fn refused(path: &Path, sentence: &str) -> Slot {
    Slot::Refused {
        path: Some(path.to_owned()),
        sentence: sentence.to_owned(),
        kept: None,
    }
}

fn searching(slot: &Slot) -> bool {
    matches!(slot, Slot::Searching { .. })
}

/// Picks a path the way Choose does once the person chose it, and waits for the search's answer.
fn pick(run: &mut Run, which: Which, path: &Path) -> (Slot, Slot) {
    run.handle(Event::Typed(which, path.to_owned()));
    run.until("the search starts", |screen| match which {
        Which::Folder => searching(&screen.folder),
        Which::Exe => searching(&screen.exe),
    });
    let screen = run.until("the search answers", |screen| {
        !searching(&screen.folder) && !searching(&screen.exe)
    });
    (screen.folder, screen.exe)
}

#[test]
fn a_picked_folder_fills_the_exe_with_how_it_was_found() {
    let home = Home::new("folder-pick");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game-exe/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());

    let (folder, found) = pick(&mut run, Which::Folder, &game);
    assert_eq!(folder, filled(&game, Origin::Chosen));
    assert_eq!(found, filled(&exe, Origin::FoundBeside));
    let screen = run.until("ready", |screen| screen.stage == Stage::Ready);
    assert_eq!(screen.stage, Stage::Ready);
}

#[test]
fn a_picked_exe_fills_the_folder_with_how_it_was_found() {
    let home = Home::new("exe-pick");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());

    let (folder, picked) = pick(&mut run, Which::Exe, &exe);
    assert_eq!(picked, filled(&exe, Origin::Chosen));
    assert_eq!(folder, filled(&game, Origin::FoundInside));
}

#[test]
fn several_game_folders_are_a_list_and_the_one_picked_finds_its_exe() {
    let home = Home::new("several-folders");
    let first = home.game_folder("pack/first");
    let second = home.game_folder("pack/second");
    let exe = home.exe("pack/second/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());

    let (folder, _) = pick(&mut run, Which::Folder, &home.games.join("pack"));
    assert_eq!(
        folder,
        Slot::Several {
            path: Some(home.games.join("pack")),
            sentence: "Multiple game folders found.".to_owned(),
            matches: vec![
                Match {
                    path: first,
                    origin: None
                },
                Match {
                    path: second.clone(),
                    origin: None
                },
            ],
        }
    );

    run.handle(Event::PickMatch(Which::Folder, 1));
    let screen = run.until("the exe of the picked folder", |screen| {
        matches!(screen.exe, Slot::Filled { .. })
    });
    assert_eq!(screen.folder, filled(&second, Origin::FoundBelow));
    assert_eq!(screen.exe, filled(&exe, Origin::FoundInside));
}

#[test]
fn several_exes_are_a_list_and_the_one_picked_fills_the_slot() {
    let home = Home::new("several-exes");
    let game = home.game_folder("my-game");
    let near = home.exe("my-game/game.exe");
    let below = home.exe("my-game/bin/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());

    let (folder, exes) = pick(&mut run, Which::Folder, &game);
    assert_eq!(folder, filled(&game, Origin::Chosen));
    assert_eq!(
        exes,
        Slot::Several {
            path: None,
            sentence: "Multiple exes found.".to_owned(),
            matches: vec![
                Match {
                    path: near,
                    origin: Some(Origin::FoundInside)
                },
                Match {
                    path: below.clone(),
                    origin: Some(Origin::FoundInside)
                },
            ],
        }
    );

    run.handle(Event::PickMatch(Which::Exe, 1));
    let screen = run.until("the picked exe", |screen| {
        matches!(screen.exe, Slot::Filled { .. })
    });
    assert_eq!(screen.exe, filled(&below, Origin::FoundInside));
    assert_eq!(home.settings().game_exe, Some(below));
}

#[test]
fn several_game_folders_naming_the_exe_are_a_list() {
    let home = Home::new("several-namers");
    let own = home.game_folder("my-game");
    let beside = home.game_folder("copy");
    let exe = home.exe("my-game/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());

    let (folders, _) = pick(&mut run, Which::Exe, &exe);
    assert_eq!(
        folders,
        Slot::Several {
            path: None,
            sentence: "Multiple game folders use this exe.".to_owned(),
            matches: vec![
                Match {
                    path: own,
                    origin: Some(Origin::FoundInside)
                },
                Match {
                    path: beside,
                    origin: Some(Origin::FoundBeside)
                },
            ],
        }
    );
}

#[test]
fn a_pick_that_cannot_be_used_says_why_in_its_slot() {
    let home = Home::new("refused");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let empty = home.file("empty.exe", b"");
    let text = home.file("notes.exe", b"no program");
    let percent = home.game_folder("100%");
    let plain = home.games.join("plain");
    fs::create_dir_all(&plain).expect("create a folder without the game");
    let missing = home.games.join("gone");
    let mut run = Run::start(&home, &FakeCheck::default());

    let cases: [(Which, &PathBuf, &str); 8] = [
        (Which::Folder, &missing, "folder not found."),
        (Which::Exe, &missing, "file not found."),
        (Which::Folder, &exe, "This is not a folder."),
        (Which::Exe, &game, "This is not the game's exe."),
        (Which::Exe, &empty, "This file is empty."),
        (Which::Exe, &text, "This is not a Windows program."),
        (
            Which::Folder,
            &percent,
            "Can't pass a path with a percent sign to larp. Rename that folder, or move the game \
             somewhere else.",
        ),
        (Which::Folder, &plain, "No game files found."),
    ];
    for (which, path, sentence) in cases {
        let (folder, exe) = pick(&mut run, which, path);
        let slot = match which {
            Which::Folder => folder,
            Which::Exe => exe,
        };
        assert_eq!(
            slot,
            refused(path, sentence),
            "{which:?} {}",
            path.display()
        );
    }
    // No engine text reaches a slot; it goes to the terminal.
    let log = run.log.lock().expect("the log").join("\n");
    assert!(log.contains("percent sign (%)"), "{log}");
}

#[test]
fn a_folder_without_its_exe_says_to_choose_the_exe() {
    let home = Home::new("no-exe");
    let game = home.game_folder("my-game");
    let mut run = Run::start(&home, &FakeCheck::default());

    let (folder, exe) = pick(&mut run, Which::Folder, &game);
    assert_eq!(folder, filled(&game, Origin::Chosen));
    assert_eq!(exe, Slot::NotFound);
}

/// An exe that a search found is as good as one picked by hand: a refused folder leaves it, a list
/// of several games leaves it in the settings, and only another game's folder takes it away.
#[test]
fn a_found_exe_goes_only_with_the_folder_it_was_found_from() {
    let home = Home::new("found-goes");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let plain = home.games.join("plain");
    fs::create_dir_all(&plain).expect("create a folder without the game");
    home.game_folder("pack/first");
    home.game_folder("pack/second");
    let bare = home.game_folder("new/box/bare");
    let mut run = Run::start(&home, &FakeCheck::default());

    let found_inside = filled(&exe, Origin::FoundInside);
    for (next, shown, kept) in [
        (&plain, &found_inside, Some(&exe)),
        (&home.games.join("pack"), &Slot::Empty, Some(&exe)),
        (&home.games.join("gone"), &found_inside, Some(&exe)),
        (&bare, &Slot::NotFound, None),
    ] {
        let (_, found) = pick(&mut run, Which::Folder, &game);
        assert_eq!(found, found_inside);
        let (folder, found) = pick(&mut run, Which::Folder, next);
        assert_eq!(&found, shown, "after {folder:?}");
        assert_eq!(home.settings().game_exe.as_ref(), kept, "after {folder:?}");
    }
}

#[test]
fn two_paths_picked_by_hand_stay_together() {
    let home = Home::new("by-hand");
    let game = home.game_folder("my-game");
    let elsewhere = home.exe("elsewhere/far/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());

    let (_, exe) = pick(&mut run, Which::Folder, &game);
    assert_eq!(exe, Slot::NotFound);
    let (folder, exe) = pick(&mut run, Which::Exe, &elsewhere);
    assert_eq!(folder, filled(&game, Origin::Chosen));
    assert_eq!(exe, filled(&elsewhere, Origin::Chosen));
}

#[test]
fn an_exe_from_elsewhere_replaces_the_one_the_folder_brought() {
    let home = Home::new("own-and-far");
    let game = home.game_folder("my-game");
    let own = home.exe("my-game/game.exe");
    let elsewhere = home.exe("elsewhere/far/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());

    let (_, exe) = pick(&mut run, Which::Folder, &game);
    assert_eq!(exe, filled(&own, Origin::FoundInside));
    let (folder, exe) = pick(&mut run, Which::Exe, &elsewhere);
    assert_eq!(folder, filled(&game, Origin::Chosen));
    assert_eq!(exe, filled(&elsewhere, Origin::Chosen));
    let kept = home.settings();
    assert_eq!(
        (kept.game_folder, kept.game_exe),
        (Some(game), Some(elsewhere))
    );
}

static HELD: AtomicBool = AtomicBool::new(true);

/// A search on a drive that does not answer until the test lets it.
fn sleeping_drive(picked: &Path, cancel: &Cancel) -> Result<FolderAnswer, Stop> {
    while HELD.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
    find::exe_from_folder(picked, cancel)
}

#[test]
fn a_sleeping_drive_says_so_freezes_nothing_and_a_new_pick_replaces_it() {
    let home = Home::new("sleeping");
    // Far from the game, so that the exe's search does not find it as well.
    let asleep = home.root.join("drive/asleep");
    fs::create_dir_all(&asleep).expect("create the sleeping drive's folder");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Setup {
            exe_from_folder: sleeping_drive,
            ..Setup::default()
        },
    );

    run.handle(Event::Typed(Which::Folder, asleep.clone()));
    let screen = run.until("the search starts", |screen| searching(&screen.folder));
    assert_eq!(
        screen.folder,
        Slot::Searching {
            path: asleep,
            slow: false
        }
    );
    let screen = run.until("the search says it takes long", |screen| {
        matches!(screen.folder, Slot::Searching { slow: true, .. })
    });
    assert_eq!(screen.exe, Slot::Empty);

    // The launcher answers while the drive sleeps.
    run.handle(Event::Allow(Access::Network, true));
    let screen = run.until("the switch moved", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    assert!(searching(&screen.folder));

    // A second pick while the first one hangs replaces it.
    let (folder, found) = pick(&mut run, Which::Exe, &exe);
    assert_eq!(folder, filled(&game, Origin::FoundInside));
    assert_eq!(found, filled(&exe, Origin::Chosen));

    HELD.store(false, Ordering::SeqCst);
    let later = run.during(Duration::from_secs(2));
    assert!(
        later
            .iter()
            .all(|screen| screen.folder == filled(&game, Origin::FoundInside)),
        "the dropped search changed the screen: {later:?}"
    );
}

#[test]
fn a_path_with_bytes_that_are_no_text_is_found_and_kept() {
    let home = Home::new("bytes");
    let name = std::ffi::OsStr::from_bytes(b"g\xffme");
    let game = home.games.join(name);
    fs::create_dir_all(&game).expect("create the game folder");
    fs::write(game.join("MicrosoftGame.Config"), crate::CONFIG).expect("write the config");
    fs::write(game.join("game.exe"), crate::EXE).expect("write the exe");
    let mut run = Run::start(&home, &FakeCheck::default());

    let (folder, exe) = pick(&mut run, Which::Folder, &game);
    assert_eq!(folder, filled(&game, Origin::Chosen));
    assert_eq!(exe, filled(&game.join("game.exe"), Origin::FoundInside));
    assert_eq!(home.settings().game_folder, Some(game));
}
