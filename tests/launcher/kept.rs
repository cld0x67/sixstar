//! What the person chose comes back at the next start, and the launcher's folders are opened
//! through `engine::state` (C1-c).

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sixstar::engine::find::{self, Cancel, FolderAnswer, Stop};
use sixstar::engine::state::{Settings, State};
use sixstar::ui::{Access, Event, Origin, Screen, Section, Slot, Stage, Which};

use crate::{FakeCheck, Home, Run, Setup};

const ALREADY_OPEN: &str =
    "Sixstar is already open. Switch to that window, or close it and open Sixstar again.";

/// A launcher on folders that an earlier one in this test held, and its first screen after the
/// check. The earlier one lets go of them on its own thread, and for a moment a child process that
/// another test starts holds a copy of their claims as well.
fn start_once_free(home: &Home) -> (Run, Screen) {
    for _ in 0..100 {
        let mut run = Run::start(home, &FakeCheck::default());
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

/// The real sound server is saved once confirmed, comes back at the next start, and goes off with
/// Advanced's Back to recommended.
#[test]
fn the_real_sound_server_comes_back_at_the_next_start() {
    let home = Home::new("kept-sound-server");
    {
        let (mut run, screen) = start_once_free(&home);
        assert_eq!(screen.more.advanced.real_sound_server, Some(false));
        assert!(!screen.more.advanced.changed);
        run.handle(Event::RealSoundServer(true));
        let on = run.until("turned on", |screen| {
            screen.more.advanced.real_sound_server == Some(true)
        });
        assert!(on.more.advanced.changed);
    }
    assert!(home.settings().real_sound_server);

    let (mut run, screen) = start_once_free(&home);
    assert_eq!(screen.more.advanced.real_sound_server, Some(true));
    run.handle(Event::Recommended(Section::Advanced));
    let off = run.until("back to recommended", |screen| {
        screen.more.advanced.real_sound_server == Some(false)
    });
    assert!(!off.more.advanced.changed);
    assert!(!home.settings().real_sound_server);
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
            "Sixstar can't open its data folder. Check that its drive is plugged in, or choose \
             another one in More settings."
                .to_owned()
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
            "Sixstar can't open its data folder. Check that its drive is plugged in, or choose \
             another one in More settings."
                .to_owned()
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

#[test]
fn a_kept_folder_stays_kept_while_a_list_is_open() {
    let home = Home::new("kept-through-list");
    let kept_game = home.game_folder("kept-game");
    home.game_folder("pack/first");
    home.game_folder("pack/second");
    let far = home.exe("far/away/game.exe");
    let mut kept = Settings::default();
    kept.game_folder = Some(kept_game.clone());
    kept.save(&home.folders().config)
        .expect("keep a game folder");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("the kept folder", |screen| {
        matches!(screen.folder, Slot::Filled { .. })
    });

    run.handle(Event::Typed(Which::Folder, home.games.join("pack")));
    run.until("the list", |screen| {
        matches!(screen.folder, Slot::Several { .. })
    });
    run.handle(Event::Allow(Access::Network, true));
    run.until("the switch moved", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    assert_eq!(home.settings().game_folder, Some(kept_game.clone()));

    // An exe picked by hand with no game folder near it leaves the list for the person.
    run.handle(Event::Typed(Which::Exe, far));
    let screen = run.until("the exe's search answered", |screen| {
        matches!(screen.exe, Slot::Filled { .. })
    });
    assert!(
        matches!(screen.folder, Slot::Several { .. }),
        "{:?}",
        screen.folder
    );
    assert_eq!(home.settings().game_folder, Some(kept_game));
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
