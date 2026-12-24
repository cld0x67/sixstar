//! What the person chose comes back at the next start, and the launcher's folders are opened
//! through `engine::state` (C1-c).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sixstar::engine::find::{self, Cancel, FolderAnswer, Stop};
use sixstar::engine::state::{Settings, State};
use sixstar::ui::{Access, Event, Origin, Screen, Slot, Stage, Which};

use crate::{FakeCheck, Home, Run, Setup};

const ALREADY_OPEN: &str = "Another SixStar window is already open.";

/// A launcher on folders that an earlier one in this test held, and its first screen after the
/// check. The earlier one lets go of them on its own thread, and for a moment a child process that
/// another test starts holds a copy of their claims as well.
fn start_once_free(home: &Home) -> (Run, Screen) {
    start_with_once_free(home, Setup::default)
}

fn start_with_once_free(home: &Home, setup: fn() -> Setup) -> (Run, Screen) {
    for _ in 0..100 {
        let mut run = Run::start_with(home, &FakeCheck::default(), setup());
        let screen = run.until("the check answered", |screen| {
            screen.stage != Stage::Checking
        });
        if screen.stage != Stage::Blocked(ALREADY_OPEN.to_owned()) {
            return (run, screen);
        }
        drop(run);
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the folders stayed claimed");
}

#[test]
fn paths_switches_and_the_data_folder_come_back_at_the_next_start() {
    let home = Home::new("kept");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let chosen_data = home.root.join("chosen-data");
    let mut chosen = Settings::default();
    chosen.data_folder = Some(chosen_data.clone());
    chosen
        .save(&home.folders().config)
        .expect("save the chosen data folder");
    {
        let mut run = Run::start(&home, &FakeCheck::default());
        run.handle(Event::Typed(Which::Folder, game.clone()));
        run.until("the exe is found", |screen| {
            matches!(screen.exe, Slot::Filled { .. })
        });
        run.handle(Event::Allow(Access::Sound, false));
        run.handle(Event::Allow(Access::Network, true));
        run.until("both switches moved", |screen| {
            screen.allowed == BTreeSet::from([Access::Controller, Access::Network])
        });
    }
    let settings = home.settings();
    assert_eq!(settings.game_folder.as_ref(), Some(&game));
    assert_eq!(settings.game_exe.as_ref(), Some(&exe));
    assert_eq!(settings.data_folder.as_ref(), Some(&chosen_data));
    assert!(
        chosen_data.join("instance.lock").exists(),
        "the chosen data folder was not used"
    );

    let (_run, screen) = start_once_free(&home);
    assert_eq!(screen.stage, Stage::Ready);
    assert_eq!(
        screen.folder,
        Slot::Filled {
            path: game,
            origin: Origin::Chosen
        }
    );
    assert_eq!(
        screen.exe,
        Slot::Filled {
            path: exe,
            origin: Origin::Chosen
        }
    );
    assert_eq!(
        screen.allowed,
        BTreeSet::from([Access::Controller, Access::Network])
    );
}

#[test]
fn a_used_data_folder_that_is_gone_is_not_made_anew() {
    let home = Home::new("gone-data");
    let drive = home.root.join("drive");
    let chosen = drive.join("sixstar");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    {
        let mut state = State::open(home.folders()).expect("open the folders");
        let settings = state.settings_mut();
        settings.data_folder = Some(chosen);
        settings.game_folder = Some(game);
        settings.game_exe = Some(exe);
        state.save().expect("save the choice");
    }
    {
        let mut state = State::open(home.folders()).expect("open the chosen data folder");
        drop(state.judge().expect("use it once"));
    }
    fs::remove_dir_all(&drive).expect("unplug the drive");

    let (_run, screen) = start_once_free(&home);
    assert_eq!(
        screen.stage,
        Stage::Blocked(
            "Can't open the data folder. Choose a different one in More settings.".to_owned()
        )
    );
    assert!(!drive.exists(), "the data folder was made anew");
}

#[test]
fn a_chosen_data_folder_counts_as_used_after_a_start_that_changed_nothing() {
    let home = Home::new("used-unchanged");
    let drive = home.root.join("drive");
    let mut chosen = Settings::default();
    chosen.data_folder = Some(drive.join("sixstar"));
    chosen.game_folder = Some(home.game_folder("my-game"));
    chosen.game_exe = Some(home.exe("my-game/game.exe"));
    chosen
        .save(&home.folders().config)
        .expect("save the chosen data folder");
    let (run, screen) = start_once_free(&home);
    assert_eq!(screen.stage, Stage::Ready);
    drop(run);
    fs::remove_dir_all(&drive).expect("unplug the drive");

    let (_run, screen) = start_once_free(&home);
    assert_eq!(
        screen.stage,
        Stage::Blocked(
            "Can't open the data folder. Choose a different one in More settings.".to_owned()
        )
    );
    assert!(!drive.exists(), "the data folder was made anew");
}

#[test]
fn a_kept_path_survives_a_chooser_that_could_not_open() {
    let home = Home::new("kept-through-typing");
    let game = home.game_folder("my-game");
    let mut kept = Settings::default();
    kept.game_folder = Some(game.clone());
    kept.save(&home.folders().config)
        .expect("keep a game folder");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the kept folder", |screen| {
        matches!(screen.folder, Slot::Filled { .. })
    });

    // No portal answers in the test: Change asks for the path to be typed.
    run.handle(Event::ChooseFolder);
    run.until("the box to type in", |screen| {
        matches!(screen.folder, Slot::Typing { .. })
    });
    run.handle(Event::Allow(Access::Network, true));
    run.until("the switch moved", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    let settings = home.settings();
    assert!(settings.network, "the switch was not saved");
    assert_eq!(settings.game_folder, Some(game));
}

static HELD: AtomicBool = AtomicBool::new(true);

/// A folder search that does not answer until the test lets it.
fn held(picked: &Path, cancel: &Cancel) -> Result<FolderAnswer, Stop> {
    while HELD.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
    find::exe_from_folder(picked, cancel)
}

#[test]
fn a_hand_picked_folder_stays_when_the_exe_is_picked_while_its_search_runs() {
    let home = Home::new("picked-while-searching");
    let game = home.game_folder("my-game");
    let far = home.exe("far/away/game.exe");
    let kept_game = home.game_folder("kept-game");
    let mut kept = Settings::default();
    kept.game_folder = Some(kept_game.clone());
    kept.save(&home.folders().config)
        .expect("keep a game folder");
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Setup {
            exe_from_folder: held,
            ..Setup::default()
        },
    );
    run.handle(Event::Typed(Which::Folder, game.clone()));
    run.until("the folder's search runs", |screen| {
        matches!(screen.folder, Slot::Searching { .. })
    });
    // A switch moved meanwhile leaves the kept folder in the settings.
    run.handle(Event::Allow(Access::Network, true));
    run.until("the switch moved", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    assert_eq!(home.settings().game_folder, Some(kept_game));

    run.handle(Event::Typed(Which::Exe, far.clone()));
    let screen = run.until("the exe's search answered", |screen| {
        matches!(screen.exe, Slot::Filled { .. })
    });
    HELD.store(false, Ordering::SeqCst);
    let chosen = |path: &Path| Slot::Filled {
        path: path.to_owned(),
        origin: Origin::Chosen,
    };
    assert_eq!(screen.folder, chosen(&game));
    assert_eq!(screen.exe, chosen(&far));
    let settings = home.settings();
    assert_eq!(settings.game_folder, Some(game));
    assert_eq!(settings.game_exe, Some(far));
}

/// A list of several games is no choice yet: the settings hold the earlier game whole while it is
/// open, also beside an exe picked meanwhile and after the window closed over it. One of the list
/// takes its place.
#[test]
fn an_open_list_keeps_the_earlier_game_until_one_is_picked() {
    let (home, [folder, exe]) = with_an_earlier_game("kept-through-list");
    let first = home.game_folder("new/pack/first");
    let first_exe = home.exe("new/pack/first/game.exe");
    home.game_folder("new/pack/second");
    let far = home.exe("far/box/alone/game.exe");
    let earlier = (Some(folder), Some(exe));
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the earlier game", |screen| screen.stage == Stage::Ready);

    run.handle(Event::Typed(Which::Folder, home.games.join("new/pack")));
    run.until("the list", |screen| {
        matches!(screen.folder, Slot::Several { .. })
    });
    run.handle(Event::Allow(Access::Network, true));
    run.until("the switch moved", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    assert_eq!(kept_paths(&home), earlier);

    // An exe picked by hand with no game folder near it leaves the list for the person.
    run.handle(Event::Typed(Which::Exe, far.clone()));
    let screen = run.until("the exe's search answered", |screen| {
        matches!(screen.exe, Slot::Filled { .. })
    });
    assert!(
        matches!(screen.folder, Slot::Several { .. }),
        "{:?}",
        screen.folder
    );
    assert_eq!(kept_paths(&home), earlier);

    // A refused exe leaves that one on the page.
    run.handle(Event::Typed(Which::Exe, home.games.join("absent.exe")));
    let refused = run.until("the refusal", |screen| {
        matches!(screen.exe, Slot::Refused { .. })
    });
    assert_eq!(refused.exe.path(), Some(far.as_path()));
    assert!(
        matches!(refused.folder, Slot::Several { .. }),
        "{:?}",
        refused.folder
    );
    assert_eq!(kept_paths(&home), earlier);
    drop(run);
    assert_eq!(kept_paths(&home), earlier, "after the window closed");

    let (mut run, screen) = start_once_free(&home);
    assert_eq!(screen.stage, Stage::Ready);
    run.handle(Event::Typed(Which::Folder, home.games.join("new/pack")));
    run.until("the list again", |screen| {
        matches!(screen.folder, Slot::Several { .. })
    });
    run.handle(Event::PickMatch(Which::Folder, 0));
    run.until("the one picked", |screen| {
        screen.folder.path() == Some(first.as_path())
    });
    assert_eq!(kept_paths(&home), (Some(first), Some(first_exe)));
}

/// A home whose settings hold a game that was found whole, far from where the tests pick others.
fn with_an_earlier_game(name: &str) -> (Home, [PathBuf; 2]) {
    let home = Home::new(name);
    let folder = home.game_folder("earlier/box/game");
    let exe = home.exe("earlier/box/game/game.exe");
    let mut kept = Settings::default();
    kept.game_folder = Some(folder.clone());
    kept.game_exe = Some(exe.clone());
    kept.save(&home.folders().config).expect("keep a game");
    (home, [folder, exe])
}

fn kept_paths(home: &Home) -> (Option<PathBuf>, Option<PathBuf>) {
    let settings = home.settings();
    (settings.game_folder, settings.game_exe)
}

/// What a person picks after an earlier game never stands beside that game's other path: not in the
/// window, not in the settings and not after a restart. A pick that is refused leaves the earlier
/// game whole, and an exe no folder is found for joins the folder picked by hand.
#[test]
fn a_pick_leaves_nothing_of_the_earlier_game_beside_it() {
    type Paths = (Option<PathBuf>, Option<PathBuf>);
    type Pick = fn(&Home, &[PathBuf; 2]) -> (Which, PathBuf, Paths);
    let picks: [(&str, Pick); 5] = [
        ("a folder with two exes", |home, _| {
            let game = home.game_folder("new/box/twin");
            home.exe("new/box/twin/game.exe");
            home.exe("new/box/twin/bin/game.exe");
            (Which::Folder, game.clone(), (Some(game), None))
        }),
        ("a folder without an exe", |home, _| {
            let game = home.game_folder("new/box/bare");
            (Which::Folder, game.clone(), (Some(game), None))
        }),
        ("an exe that two folders name", |home, _| {
            home.game_folder("new/box/own");
            home.game_folder("new/box/copy");
            let exe = home.exe("new/box/own/game.exe");
            (Which::Exe, exe.clone(), (None, Some(exe)))
        }),
        // The one path that stays: an exe can lie far from the folder it plays.
        ("an exe without a folder", |home, [folder, _]| {
            let exe = home.exe("new/box/alone/deep/game.exe");
            (Which::Exe, exe.clone(), (Some(folder.clone()), Some(exe)))
        }),
        ("a folder without a game", |home, [folder, exe]| {
            let plain = home.games.join("new/box/plain");
            fs::create_dir_all(&plain).expect("make a folder without a game");
            (
                Which::Folder,
                plain,
                (Some(folder.clone()), Some(exe.clone())),
            )
        }),
    ];
    for (what, pick) in picks {
        let (home, earlier) = with_an_earlier_game("earlier-game");
        let (which, path, expected) = pick(&home, &earlier);
        let mut run = Run::start(&home, &FakeCheck::default());
        run.until("the earlier game", |screen| screen.stage == Stage::Ready);
        run.handle(Event::Typed(which, path));
        run.until(what, |screen| {
            matches!(screen.folder, Slot::Searching { .. })
                || matches!(screen.exe, Slot::Searching { .. })
        });
        let answered = run.until(what, |screen| {
            !matches!(screen.folder, Slot::Searching { .. })
                && !matches!(screen.exe, Slot::Searching { .. })
        });
        let shown = |screen: &Screen| {
            (
                screen.folder.path().map(Path::to_path_buf),
                screen.exe.path().map(Path::to_path_buf),
            )
        };
        assert_eq!(shown(&answered), expected, "{what}");
        assert_eq!(kept_paths(&home), expected, "{what}, in the settings");
        run.handle(Event::Allow(Access::Network, true));
        run.until("the switch moved", |screen| {
            screen.allowed.contains(&Access::Network)
        });
        assert_eq!(kept_paths(&home), expected, "{what}, after another change");
        drop(run);
        let (_run, screen) = start_once_free(&home);
        assert_eq!(shown(&screen), expected, "{what}, after a restart");
    }
}

static CUT_OFF: AtomicBool = AtomicBool::new(true);

fn wait_until_cut_off() {
    while CUT_OFF.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A search that another pick cuts off confirmed nothing: until the last one answers, the settings
/// hold the earlier game whole.
#[test]
fn a_search_that_is_cut_off_mixes_no_two_games_in_the_settings() {
    let (home, earlier) = with_an_earlier_game("cut-off");
    let [folder, exe] = earlier;
    let next = home.game_folder("new/box/game");
    let lone = home.exe("far/box/alone/game.exe");
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Setup {
            exe_from_folder: |picked, cancel| {
                wait_until_cut_off();
                find::exe_from_folder(picked, cancel)
            },
            folder_from_exe: |picked, cancel| {
                wait_until_cut_off();
                find::folder_from_exe(picked, cancel)
            },
            ..Setup::default()
        },
    );
    run.until("the earlier game", |screen| screen.stage == Stage::Ready);
    run.handle(Event::Typed(Which::Folder, next.clone()));
    run.until("the folder's search", |screen| {
        matches!(screen.folder, Slot::Searching { .. })
    });
    run.handle(Event::Typed(Which::Exe, lone.clone()));
    run.until("the exe's search", |screen| {
        matches!(screen.exe, Slot::Searching { .. })
    });
    run.handle(Event::Allow(Access::Network, true));
    let screen = run.until("the switch moved", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    assert_eq!(screen.exe.path(), None, "Play was on during a search");
    assert_eq!(kept_paths(&home), (Some(folder), Some(exe)));
    CUT_OFF.store(false, Ordering::SeqCst);
    run.until("both picks", |screen| screen.exe.path().is_some());
    assert_eq!(kept_paths(&home), (Some(next), Some(lone)));
}

static ASLEEP: AtomicBool = AtomicBool::new(true);

/// A path that was typed as the window closed is searched from before the launcher ends, so that the
/// next start has it: with what the search found, and alone where a list stayed open. A search that
/// still runs after the wait keeps the path that was typed, alone, and the earlier game's other
/// path goes. That case takes the second the launcher waits.
#[test]
fn a_path_typed_as_the_window_closes_is_there_at_the_next_start() {
    let (home, _earlier) = with_an_earlier_game("typed-at-the-end");
    let next = home.game_folder("new/box/game");
    let exe = home.exe("new/box/game/game.exe");
    let twin = home.game_folder("other/box/twin");
    home.exe("other/box/twin/game.exe");
    home.exe("other/box/twin/bin/game.exe");
    let type_and_close = |picked: &Path, setup: fn() -> Setup| {
        let (run, screen) = start_with_once_free(&home, setup);
        assert_eq!(screen.stage, Stage::Ready);
        run.handle(Event::Typed(Which::Folder, picked.to_owned()));
        drop(run);
        kept_paths(&home)
    };
    let slow = || Setup {
        exe_from_folder: |picked, cancel| {
            while ASLEEP.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            find::exe_from_folder(picked, cancel)
        },
        ..Setup::default()
    };
    assert_eq!(type_and_close(&next, slow), (Some(next.clone()), None));
    ASLEEP.store(false, Ordering::SeqCst);
    assert_eq!(
        type_and_close(&next, Setup::default),
        (Some(next.clone()), Some(exe))
    );
    assert_eq!(
        type_and_close(&twin, Setup::default),
        (Some(twin.clone()), None)
    );
}

static BESIDE_A_BOX: AtomicBool = AtomicBool::new(true);

/// What a search finds for a slot goes under the box a person types in there, which stays open.
#[test]
fn the_answer_of_a_search_leaves_an_open_box_alone() {
    let home = Home::new("box-over-a-search");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Setup {
            exe_from_folder: |picked, cancel| {
                while BESIDE_A_BOX.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                find::exe_from_folder(picked, cancel)
            },
            ..Setup::default()
        },
    );
    run.handle(Event::Typed(Which::Folder, game.clone()));
    run.handle(Event::ChooseExe);
    run.until("the box", |screen| {
        matches!(screen.exe, Slot::Typing { .. })
    });
    BESIDE_A_BOX.store(false, Ordering::SeqCst);
    let found = run.until("the search answered", |screen| {
        matches!(screen.folder, Slot::Filled { .. })
    });
    assert!(
        matches!(found.exe, Slot::Typing { .. }),
        "the box went: {:?}",
        found.exe
    );
    run.handle(Event::StopTyping(Which::Exe));
    run.until("the exe under it", |screen| {
        screen.exe.path() == Some(exe.as_path())
    });
    assert_eq!(kept_paths(&home), (Some(game), Some(exe)));
}

/// A box to type in that is closed again leaves everything as it was, Play included.
#[test]
fn a_box_closed_without_a_new_path_changes_nothing() {
    let (home, earlier) = with_an_earlier_game("box-closed");
    let mut run = Run::start(&home, &FakeCheck::default());
    let before = run.until("the earlier game", |screen| screen.stage == Stage::Ready);
    for (which, choose) in [
        (Which::Folder, Event::ChooseFolder),
        (Which::Exe, Event::ChooseExe),
    ] {
        let slot = |screen: &Screen| match which {
            Which::Folder => screen.folder.clone(),
            Which::Exe => screen.exe.clone(),
        };
        // The button beside the box asks for the chooser once more.
        for _ in 0..2 {
            run.handle(choose.clone());
            let open = run.until("the box", |screen| {
                matches!(slot(screen), Slot::Typing { .. })
            });
            let Slot::Typing { earlier, .. } = slot(&open) else {
                unreachable!("the screen waited for")
            };
            assert_eq!(*earlier, slot(&before), "{which:?}");
            run.during(Duration::from_millis(200));
        }
        run.handle(Event::StopTyping(which));
        let closed = run.until("the box closed", |screen| {
            !matches!(slot(screen), Slot::Typing { .. })
        });
        assert_eq!(closed.folder, before.folder, "{which:?}");
        assert_eq!(closed.exe, before.exe, "{which:?}");
        assert_eq!(closed.stage, before.stage, "{which:?}");
        assert_eq!(closed.saves, before.saves, "{which:?}");
        let [folder, exe] = earlier.clone();
        assert_eq!(kept_paths(&home), (Some(folder), Some(exe)), "{which:?}");
    }
}

static EXE_ASLEEP: AtomicBool = AtomicBool::new(true);

fn slow_exe_pick(picked: &Path, cancel: &Cancel) -> Result<find::ExeAnswer, Stop> {
    while EXE_ASLEEP.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
    find::folder_from_exe(picked, cancel)
}

/// A refused folder does not take the saved folder away from a lone exe picked after it: the exe
/// joins the folder the settings hold, as it does with no refusal before.
#[test]
fn a_refused_folder_keeps_the_saved_folder_beside_a_lone_exe() {
    let (home, [folder, _]) = with_an_earlier_game("refused-lone-exe");
    let far = home.exe("new/box/alone/deep/game.exe");
    let absent = home.games.join("new/box/absent");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the earlier game", |screen| screen.stage == Stage::Ready);

    run.handle(Event::Typed(Which::Folder, absent));
    run.until("the folder's search", |screen| {
        matches!(screen.folder, Slot::Searching { .. })
    });
    let refused = run.until("the refusal", |screen| {
        matches!(screen.folder, Slot::Refused { .. })
    });
    assert_eq!(refused.folder.path(), Some(folder.as_path()));

    run.handle(Event::Typed(Which::Exe, far.clone()));
    run.until("the exe's search", |screen| {
        matches!(screen.exe, Slot::Searching { .. })
    });
    let answered = run.until("the exe's search answered", |screen| {
        !matches!(screen.folder, Slot::Searching { .. })
            && !matches!(screen.exe, Slot::Searching { .. })
    });
    assert!(
        matches!(
            &answered.folder,
            Slot::Refused {
                kept: Some(kept),
                ..
            } if kept == &folder
        ),
        "{:?}",
        answered.folder
    );
    assert_eq!(answered.exe.path(), Some(far.as_path()));
    assert_eq!(kept_paths(&home), (Some(folder), Some(far)));
}

/// A folder whose config cannot be read is refused as any other pick of a folder that cannot
/// play: the saved game stays in the slot, the settings and what Play uses.
#[test]
fn a_folder_whose_config_cannot_be_read_keeps_the_saved_game() {
    let (home, [folder, exe]) = with_an_earlier_game("config-refused");
    let bad = home.file("new/box/bad/MicrosoftGame.Config", b"<Game");
    let bad_folder = bad.parent().expect("the bad folder").to_path_buf();
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the earlier game", |screen| screen.stage == Stage::Ready);

    run.handle(Event::Typed(Which::Folder, bad_folder.clone()));
    run.until("the folder's search", |screen| {
        matches!(screen.folder, Slot::Searching { .. })
    });
    let refused = run.until("the refusal", |screen| {
        matches!(screen.folder, Slot::Refused { .. })
    });
    assert!(
        matches!(
            &refused.folder,
            Slot::Refused {
                path: Some(path),
                kept: Some(kept),
                ..
            } if path == &bad_folder && kept == &folder
        ),
        "{:?}",
        refused.folder
    );
    assert_eq!(refused.exe.path(), Some(exe.as_path()));
    assert_eq!(refused.stage, Stage::Ready);
    assert_eq!(kept_paths(&home), (Some(folder), Some(exe)));
}

/// A second window refused for the first one keeps its game through a refused pick, the one the
/// file holds or another one picked in it before, and the settings hold that one once the first
/// window lets go.
#[test]
fn a_second_window_keeps_its_game_after_a_refused_pick() {
    for picks_another in [false, true] {
        let (home, earlier) = with_an_earlier_game("second-window-refused");
        let another = home.game_folder("other/box/game");
        let another_exe = home.exe("other/box/game/game.exe");
        let mut first = Run::start(&home, &FakeCheck::default());
        first.until("the first window", |screen| screen.stage == Stage::Ready);
        let mut second = Run::start(&home, &FakeCheck::default());
        let is_refused = |screen: &Screen| screen.stage == Stage::Blocked(ALREADY_OPEN.to_owned());
        let [folder, exe] = if picks_another {
            second.until("the second window", is_refused);
            second.handle(Event::Typed(Which::Folder, another.clone()));
            [another, another_exe]
        } else {
            earlier
        };
        let its_game = (Some(folder.as_path()), Some(exe.as_path()));
        second.until("its game", |screen| {
            is_refused(screen) && (screen.folder.path(), screen.exe.path()) == its_game
        });

        let missing = home.games.join("new/box/absent");
        second.handle(Event::Typed(Which::Folder, missing));
        let refused = second.until("the second window's refusal", |screen| {
            matches!(screen.folder, Slot::Refused { .. })
        });
        assert_eq!((refused.folder.path(), refused.exe.path()), its_game);

        drop(first);
        // A child process that another test starts holds a copy of the claims for a moment.
        for _ in 0..100 {
            second.launcher.came_to_front();
            let shown = second.during(Duration::from_millis(50));
            if shown.iter().any(|screen| !is_refused(screen)) {
                break;
            }
        }
        let open = second.until("the second window opens", |screen| !is_refused(screen));
        assert_eq!((open.folder.path(), open.exe.path()), its_game);
        assert_eq!(kept_paths(&home), (Some(folder), Some(exe)));
    }
}

/// A typed exe whose search still runs as the window closes keeps the saved folder beside it,
/// as the same search answered before the close does. A folder typed before it, whose search it cut
/// off, was never looked at and is not kept. Takes the second the close waits for the search
/// before keeping the typed path.
#[test]
fn a_typed_exe_that_still_searches_as_the_window_closes_keeps_the_saved_folder() {
    let (home, [folder, _]) = with_an_earlier_game("typed-exe-at-end");
    let far = home.exe("new/box/alone/deep/game.exe");
    let asleep = home.game_folder("drive/box/asleep");
    let slow = || Setup {
        exe_from_folder: until_cut_off,
        folder_from_exe: slow_exe_pick,
        ..Setup::default()
    };
    let (run, screen) = start_with_once_free(&home, slow);
    assert_eq!(screen.stage, Stage::Ready);
    run.handle(Event::Typed(Which::Folder, asleep));
    run.handle(Event::Typed(Which::Exe, far.clone()));
    drop(run);
    assert_eq!(kept_paths(&home), (Some(folder.clone()), Some(far.clone())));

    EXE_ASLEEP.store(false, Ordering::SeqCst);
    let (run, screen) = start_with_once_free(&home, Setup::default);
    assert_eq!(screen.stage, Stage::Ready);
    run.handle(Event::Typed(Which::Exe, far.clone()));
    drop(run);
    assert_eq!(kept_paths(&home), (Some(folder), Some(far)));
}

/// A search from a path that ends in `asleep`, which no test wakes: only a newer pick ends it.
fn until_cut_off(picked: &Path, cancel: &Cancel) -> Result<FolderAnswer, Stop> {
    if picked.ends_with("asleep") {
        while find::exe_from_folder(picked, cancel).is_ok() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    find::exe_from_folder(picked, cancel)
}

/// A refusal leaves the slots as they were before its search: a folder found from an earlier exe
/// goes with another exe after the refusal, as it does with none before it, also when the refused
/// pick cut off the search of another one.
#[test]
fn a_folder_found_from_an_exe_goes_after_a_refusal_as_before() {
    let home = Home::new("found-folder-refusal");
    let game = home.game_folder("found/game");
    let exe = home.exe("found/game/game.exe");
    let asleep = home.game_folder("drive/box/asleep");
    let far = home.exe("new/box/alone/deep/game.exe");
    let setup = Setup {
        exe_from_folder: until_cut_off,
        ..Setup::default()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    run.until("ready", |screen| screen.stage == Stage::Ready);
    run.handle(Event::Typed(Which::Exe, exe.clone()));
    run.until("the exe search", |screen| {
        matches!(screen.exe, Slot::Searching { .. })
    });
    let found = run.until("the folder found", |screen| {
        matches!(screen.folder, Slot::Filled { .. })
    });
    assert_eq!(found.folder.path(), Some(game.as_path()));
    assert_eq!(kept_paths(&home), (Some(game.clone()), Some(exe.clone())));

    run.handle(Event::Typed(Which::Folder, asleep));
    run.until("the slow folder's search", |screen| {
        matches!(screen.folder, Slot::Searching { .. })
    });
    let missing = home.games.join("new/box/absent");
    run.handle(Event::Typed(Which::Folder, missing));
    let refused = run.until("the refusal", |screen| {
        matches!(screen.folder, Slot::Refused { .. })
    });
    assert!(matches!(
        &refused.folder,
        Slot::Refused { kept: Some(kept), .. } if kept == &game
    ));
    assert_eq!(kept_paths(&home), (Some(game), Some(exe)));

    run.handle(Event::Typed(Which::Exe, far.clone()));
    run.until("the exe search", |screen| {
        matches!(screen.exe, Slot::Searching { .. })
    });
    let answered = run.until("the exe answered", |screen| {
        !matches!(screen.folder, Slot::Searching { .. })
            && !matches!(screen.exe, Slot::Searching { .. })
    });
    assert_eq!(answered.folder.path(), None);
    assert_eq!(answered.exe.path(), Some(far.as_path()));
    assert_eq!(kept_paths(&home), (None, Some(far)));
}

static CUT_OFF_BY_AN_EXE: AtomicBool = AtomicBool::new(true);

/// A folder whose search an exe cut off counts only once it was looked at: the earlier folder
/// stays beside that exe when the typed one holds no game, and when the window closes before
/// anybody knows. The close waits its second for the search.
#[test]
fn a_folder_an_exe_cut_off_is_looked_at_before_it_counts() {
    for closes in [true, false] {
        let (home, [folder, exe]) = with_an_earlier_game("folder-cut-off");
        let plain = home.games.join("drive/box/plain");
        fs::create_dir_all(&plain).expect("make a folder without a game");
        let far = home.exe("far/box/alone/game.exe");
        let setup = Setup {
            exe_from_folder: |picked, cancel| {
                while CUT_OFF_BY_AN_EXE.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                find::exe_from_folder(picked, cancel)
            },
            ..Setup::default()
        };
        let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
        run.until("the earlier game", |screen| screen.stage == Stage::Ready);
        run.handle(Event::Typed(Which::Folder, plain.clone()));
        run.handle(Event::Typed(Which::Exe, far.clone()));
        let answered = run.until("the exe's answer", |screen| {
            screen.exe.path() == Some(far.as_path())
        });
        assert!(
            matches!(&answered.folder, Slot::Searching { path, .. } if path == &plain),
            "{:?}",
            answered.folder
        );
        assert_eq!(kept_paths(&home), (Some(folder.clone()), Some(exe)));

        if closes {
            drop(run);
        } else {
            CUT_OFF_BY_AN_EXE.store(false, Ordering::SeqCst);
            let refused = run.until("the folder refused", |screen| {
                matches!(screen.folder, Slot::Refused { .. })
                    && screen.exe.path() == Some(far.as_path())
            });
            assert_eq!(refused.folder.path(), Some(folder.as_path()));
        }
        assert_eq!(
            kept_paths(&home),
            (Some(folder), Some(far)),
            "closes: {closes}"
        );
    }
}

/// A folder taken from a list goes with its search when an exe cuts that off, and the earlier
/// folder comes back beside the exe.
#[test]
fn a_folder_from_a_list_that_an_exe_cut_off_leaves_the_earlier_one() {
    let (home, [folder, _]) = with_an_earlier_game("list-cut-off");
    home.game_folder("new/pack/asleep");
    home.game_folder("new/pack/second");
    let far = home.exe("far/box/alone/game.exe");
    let setup = Setup {
        exe_from_folder: until_cut_off,
        ..Setup::default()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    run.until("the earlier game", |screen| screen.stage == Stage::Ready);
    run.handle(Event::Typed(Which::Folder, home.games.join("new/pack")));
    run.until("the list", |screen| {
        matches!(screen.folder, Slot::Several { .. })
    });
    run.handle(Event::PickMatch(Which::Folder, 0));
    run.until("the search of the one picked", |screen| {
        matches!(screen.folder, Slot::Searching { .. })
    });

    run.handle(Event::Typed(Which::Exe, far.clone()));
    let answered = run.until("the exe's answer", |screen| {
        screen.exe.path() == Some(far.as_path())
    });
    assert_eq!(answered.folder.path(), Some(folder.as_path()));
    assert_eq!(kept_paths(&home), (Some(folder), Some(far)));
}

/// The mirror of a refused folder beside a found exe: a refused exe leaves the folder that a
/// search found, on the page and in the settings.
#[test]
fn a_refused_exe_keeps_the_folder_a_search_found() {
    let home = Home::new("refused-exe-found-folder");
    let game = home.game_folder("found/game");
    let exe = home.exe("found/game/game.exe");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.handle(Event::Typed(Which::Exe, exe.clone()));
    run.until("the folder found", |screen| screen.folder.path().is_some());

    run.handle(Event::Typed(Which::Exe, home.games.join("absent.exe")));
    let refused = run.until("the refusal", |screen| {
        matches!(screen.exe, Slot::Refused { .. })
    });
    let its_game = (Some(game.as_path()), Some(exe.as_path()));
    assert_eq!((refused.folder.path(), refused.exe.path()), its_game);
    assert_eq!(kept_paths(&home), (Some(game), Some(exe)));
}

static CUT_OFF_BY_A_TYPO: AtomicBool = AtomicBool::new(true);

/// A refused folder that cut off the search of an exe has that search go on: the earlier game
/// stays whole until it answers, and never stands in part beside the exe of another game.
#[test]
fn a_refusal_has_the_search_it_cut_off_go_on() {
    let (home, [folder, exe]) = with_an_earlier_game("refusal-cut-off");
    let next = home.game_folder("new/box/game");
    let next_exe = home.exe("new/box/game/game.exe");
    let setup = Setup {
        folder_from_exe: |picked, cancel| {
            while CUT_OFF_BY_A_TYPO.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            find::folder_from_exe(picked, cancel)
        },
        ..Setup::default()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    run.until("the earlier game", |screen| screen.stage == Stage::Ready);
    run.handle(Event::Typed(Which::Exe, next_exe.clone()));
    run.until("the exe's search", |screen| {
        matches!(screen.exe, Slot::Searching { .. })
    });

    run.handle(Event::Typed(Which::Folder, home.games.join("absent")));
    let refused = run.until("the refusal", |screen| {
        matches!(screen.folder, Slot::Refused { .. })
    });
    assert!(
        matches!(&refused.exe, Slot::Searching { path, .. } if path == &next_exe),
        "{:?}",
        refused.exe
    );
    assert_eq!(kept_paths(&home), (Some(folder), Some(exe)));

    CUT_OFF_BY_A_TYPO.store(false, Ordering::SeqCst);
    run.until("the other game", |screen| {
        screen.folder.path() == Some(next.as_path())
            && screen.exe.path() == Some(next_exe.as_path())
    });
    assert_eq!(kept_paths(&home), (Some(next), Some(next_exe)));
}

#[test]
fn a_second_launcher_says_sixstar_is_already_open() {
    let home = Home::new("second");
    let mut first = Run::start(&home, &FakeCheck::default());
    first.until("the first one is ready", |screen| {
        screen.stage == Stage::Ready || matches!(&screen.stage, Stage::Advised(_))
    });
    let mut second = Run::start(&home, &FakeCheck::default());
    let screen = second.until("the second one is refused", |screen| {
        screen.stage == Stage::Blocked(ALREADY_OPEN.to_owned())
    });
    // Its own switches still work, from the kept settings.
    assert_eq!(
        screen.allowed,
        BTreeSet::from([Access::Sound, Access::Controller])
    );
}
