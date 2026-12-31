//! Settings do what they say: the data folder and the extra folders come from the desktop's
//! window to choose in and are judged as the start judges them, the Proton picker lists the
//! GE-Protons installed for Steam, and a change that cannot be saved says so beside its control.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sixstar::engine::state::{ExtraFolder, Proton, Settings, State};
use sixstar::ui::{Access, Event, FolderBox, Portal, ProtonSwitch, Screen, Section, Spot, Stage};

use crate::chooser::{Answer, Asked, Bus, portal};
use crate::{FakeCheck, Home, Run, Setup};

const D1: &str = "The data folder needs a full path, starting with /. Change it in Settings.";
const D2: &str = "The data folder is a file. Choose a different one in Settings.";
const D3: &str =
    "The data folder can't be in or around the game folder. Choose a different one in Settings.";
const D4: &str = "The data folder can't overlap SixStar's settings folder. Choose a different one \
                  in Settings.";
const D5: &str = "No permission to write to the data folder. Choose a different one in Settings.";
const D6: &str = "Can't open the data folder. Choose a different one in Settings.";
const D11: &str = "Couldn't save changes.";
const EXTRA_FOLDER_TO_FIX: &str = "An extra folder needs fixing in Settings.";
const DATA_FOLDER_NOT_SAVED: &str = "Couldn't save the data folder.";

fn checked(run: &mut Run) -> Screen {
    run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    })
}

/// A launcher whose desktop portal answers each choice with the next of `chosen`.
fn with_portal(home: &Home, chosen: &[&Path]) -> (Run, Bus, std::sync::mpsc::Receiver<Asked>) {
    let bus = Bus::start(&home.root);
    let asked = portal(
        &bus,
        Answer::InTurn(
            chosen
                .iter()
                .map(|path| format!("file://{}", path.display()))
                .collect(),
        ),
    );
    let run = Run::start_with(
        home,
        &FakeCheck::default(),
        Setup {
            portal: Portal::at(bus.address.clone()),
            ..Setup::default()
        },
    );
    (run, bus, asked)
}

fn keep(home: &Home, settings: &Settings) {
    settings
        .save(&home.folders().config)
        .expect("save the settings");
}

/// A folder only its owner may enter and read, as `mode` lets them.
fn folder_with_mode(path: &Path, mode: u32) -> PathBuf {
    fs::create_dir_all(path).expect("create the folder");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set its mode");
    path.to_owned()
}

#[test]
fn change_judges_the_new_data_folder_and_the_next_start_uses_it() {
    let home = Home::new("change-data-folder");
    let chosen = home.root.join("bigger-disk/sixstar");
    fs::create_dir_all(&chosen).expect("create the chosen folder");
    let (mut run, _bus, asked) = with_portal(&home, &[&chosen]);
    let before = checked(&mut run);
    assert_eq!(before.more.folders.data_folder, Some(home.folders().data));

    run.handle(Event::ChooseDataFolder);
    let shown = run.until("the new data folder", |screen| {
        screen.more.folders.data_folder.as_deref() == Some(chosen.as_path())
    });
    assert_eq!(
        asked.recv().expect("the portal was asked"),
        Asked {
            method: "OpenFile".to_owned(),
            title: "Data folder (existing files stay in the old one)".to_owned(),
            directory: true,
            current_folder: Some([home.root.as_os_str().as_encoded_bytes(), b"\0"].concat()),
            current_name: None,
            filters: Vec::new(),
        }
    );
    assert_eq!(shown.more.folders.data_folder_problem, None);
    assert_eq!(shown.stage, Stage::Ready);
    assert!(shown.more.folders.changed);
    assert_eq!(home.settings().data_folder, Some(chosen.clone()));

    drop(run);
    let mut next = Run::start(&home, &FakeCheck::default());
    let shown = checked(&mut next);
    assert_eq!(shown.more.folders.data_folder, Some(chosen));
    assert_eq!(shown.stage, Stage::Ready);
}

#[test]
fn a_refused_data_folder_says_why_beside_it_and_the_one_in_use_stays() {
    let home = Home::new("refused-data-folder");
    let game = home.game_folder("my-game");
    let mut kept = Settings::default();
    kept.game_folder = Some(game.clone());
    keep(&home, &kept);
    let file = home.file("a-file", b"text");
    let locked = folder_with_mode(&home.root.join("locked"), 0o000);
    let read_only = folder_with_mode(&home.root.join("read-only"), 0o500);
    let refused = [
        (file, D2),
        (game.join("inside"), D3),
        (home.folders().config, D4),
        (read_only.clone(), D5),
        (locked.join("inner"), D6),
    ];
    let picks: Vec<&Path> = refused.iter().map(|(path, _)| path.as_path()).collect();
    let (mut run, _bus, _asked) = with_portal(&home, &picks);
    checked(&mut run);
    for (path, sentence) in &refused {
        run.handle(Event::ChooseDataFolder);
        let shown = run.until(sentence, |screen| {
            screen.more.folders.data_folder_problem.as_deref() == Some(*sentence)
        });
        assert_eq!(
            shown.more.folders.data_folder,
            Some(home.folders().data),
            "{path:?}"
        );
        // The folder in use works: nothing blocks Play.
        assert_eq!(shown.stage, Stage::Ready, "{path:?}");
        assert_eq!(home.settings().data_folder, None, "{path:?}");
    }
    for folder in [&locked, &read_only] {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).expect("open it again");
    }
}

#[test]
fn a_data_folder_refused_at_the_start_says_why_on_its_page_and_can_be_changed_there() {
    let home = Home::new("refused-at-start");
    let mut kept = Settings::default();
    kept.data_folder = Some("relative/data".into());
    keep(&home, &kept);
    let chosen = home.root.join("good");
    let (mut run, _bus, asked) = with_portal(&home, &[&chosen]);
    let shown = run.until("refused", |screen| {
        matches!(screen.stage, Stage::Blocked(_))
    });
    assert_eq!(shown.stage, Stage::Blocked(D1.to_owned()));
    assert_eq!(shown.more.folders.data_folder_problem.as_deref(), Some(D1));
    assert_eq!(
        shown.more.folders.data_folder.as_deref(),
        Some(Path::new("relative/data"))
    );

    run.handle(Event::ChooseDataFolder);
    let shown = run.until("the new data folder", |screen| {
        screen.more.folders.data_folder.as_deref() == Some(chosen.as_path())
    });
    // A path that is not a full one gives the desktop no folder to start in.
    assert_eq!(
        asked.recv().expect("the portal was asked"),
        folder_asked("Data folder (existing files stay in the old one)", None)
    );
    assert_eq!(shown.stage, Stage::Ready);
    assert_eq!(shown.more.folders.data_folder_problem, None);
    assert_eq!(home.settings().data_folder, Some(chosen));
}

/// Another window changed the settings while this one could not open them: a data folder chosen here
/// goes on top of what that one left, and one that is refused leaves the other window's in use.
#[test]
fn a_data_folder_chosen_after_a_refused_start_keeps_what_another_window_saved() {
    for is_refused in [false, true] {
        let home = Home::new("refused-then-changed");
        let mut kept = Settings::default();
        kept.data_folder = Some("relative/data".into());
        keep(&home, &kept);
        let (good, theirs) = (home.root.join("good"), home.root.join("theirs"));
        let file = home.file("a-file", b"text");
        let chosen = if is_refused { &file } else { &good };
        let (mut run, _bus, _asked) = with_portal(&home, &[chosen]);
        run.until("refused", |screen| {
            screen.stage == Stage::Blocked(D1.to_owned())
        });
        kept.data_folder = Some(theirs.clone());
        kept.network = true;
        kept.hdr = true;
        keep(&home, &kept);

        run.handle(Event::ChooseDataFolder);
        let expected = if is_refused { &theirs } else { &good };
        let shown = run.until("open", |screen| {
            screen.more.folders.data_folder.as_ref() == Some(expected)
        });
        assert_eq!(
            shown.more.folders.data_folder_problem.as_deref(),
            is_refused.then_some(D2)
        );
        assert!(shown.allowed.contains(&Access::Network));
        assert!(shown.more.proton.on.contains(&ProtonSwitch::Hdr));
        kept.data_folder = Some(expected.clone());
        assert_eq!(home.settings(), kept);
    }
}

/// A window with a change of its own opens after another one, and the settings cannot be read by
/// then: it says so and where the old file is, as a start does, and keeps its change.
#[test]
fn a_window_that_waited_says_that_the_settings_could_not_be_read() {
    let home = Home::new("waited-unreadable");
    let file = home.folders().config.join("settings.json");
    let mut first = Run::start(&home, &FakeCheck::default());
    first.until("open", |screen| screen.stage == Stage::Ready);
    let mut second = Run::start(&home, &FakeCheck::default());
    second.until("refused", |screen| {
        matches!(screen.stage, Stage::Blocked(_))
    });
    second.handle(Event::Allow(Access::Network, true));
    second.until("its own switch", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    drop(first);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"not settings").unwrap();

    // A child process that another test starts holds a copy of the claims for a moment.
    for _ in 0..100 {
        second.launcher.came_to_front();
        second.during(Duration::from_millis(50));
        if file.with_file_name("settings.json.unreadable").exists() {
            break;
        }
    }
    second.until("where the old settings are", |screen| {
        matches!(&screen.stage, Stage::Advised(line) if line.contains("settings.json.unreadable"))
    });
    assert_eq!(
        fs::read(file.with_file_name("settings.json.unreadable")).unwrap(),
        b"not settings"
    );
    assert!(home.settings().network);
}

#[test]
fn back_to_recommended_judges_the_default_data_folder_and_uses_it() {
    let home = Home::new("recommended-data-folder");
    let chosen = home.root.join("chosen");
    let mut kept = Settings::default();
    kept.data_folder = Some(chosen.clone());
    keep(&home, &kept);
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = checked(&mut run);
    assert_eq!(shown.more.folders.data_folder, Some(chosen));

    run.handle(Event::Recommended(Section::Folders));
    let shown = run.until("the default data folder", |screen| {
        !screen.more.folders.changed
    });
    assert_eq!(shown.more.folders.data_folder, Some(home.folders().data));
    assert_eq!(home.settings().data_folder, None);
    assert_eq!(shown.stage, Stage::Ready);
}

/// In a Folders section that scrolls, BACK TO RECOMMENDED acts before the box hands over what was
/// typed: the reset stands, and the folder it dropped does not come back.
#[test]
fn back_to_recommended_drops_a_folder_typed_after_it() {
    {
        let home = Home::new("recommended-before-typed-extra");
        let shots = home.root.join("shots");
        let music = home.root.join("music");
        for folder in [&shots, &music] {
            fs::create_dir_all(folder).expect("create the folder");
        }
        let mut kept = Settings::default();
        kept.extra_folders = vec![ExtraFolder::new(shots, false)];
        keep(&home, &kept);
        let mut run = Run::start(&home, &FakeCheck::default());
        checked(&mut run);
        run.handle(Event::AddExtraFolder);
        run.until("the box", |screen| {
            screen
                .more
                .folders
                .typing
                .as_ref()
                .is_some_and(|(folder, _)| *folder == FolderBox::Extra)
        });
        run.handle(Event::Recommended(Section::Folders));
        run.handle(Event::TypedFolder(FolderBox::Extra, music));
        run.handle(Event::Allow(Access::Network, true));
        let shown = run.until("the switch moved", |screen| {
            screen.allowed.contains(&Access::Network)
        });
        assert_eq!(shown.more.folders.extra, [], "the typed folder came back");
        assert_eq!(home.settings().extra_folders, []);
    }
    {
        let home = Home::new("recommended-before-typed-data");
        let chosen = home.root.join("chosen");
        let other = home.root.join("other");
        for folder in [&chosen, &other] {
            fs::create_dir_all(folder).expect("create the folder");
        }
        let mut kept = Settings::default();
        kept.data_folder = Some(chosen.clone());
        keep(&home, &kept);
        let mut run = Run::start(&home, &FakeCheck::default());
        run.until("the chosen data folder", |screen| {
            screen.more.folders.data_folder.as_ref() == Some(&chosen)
        });
        run.handle(Event::ChooseDataFolder);
        run.until("the box", |screen| {
            screen
                .more
                .folders
                .typing
                .as_ref()
                .is_some_and(|(folder, _)| *folder == FolderBox::Data)
        });
        run.handle(Event::Recommended(Section::Folders));
        run.handle(Event::TypedFolder(FolderBox::Data, other));
        run.handle(Event::Allow(Access::Network, true));
        let shown = run.until("the switch moved", |screen| {
            screen.allowed.contains(&Access::Network)
        });
        assert_eq!(shown.more.folders.data_folder, Some(home.folders().data));
        assert_eq!(home.settings().data_folder, None);
    }
}

/// An extra folder typed with `..` is the folder it leads to, not a path to refuse.
#[test]
fn an_extra_folder_typed_with_parent_dirs_is_the_folder_it_leads_to() {
    let home = Home::new("extra-dotdot");
    let shots = home.root.join("shots");
    fs::create_dir_all(&shots).expect("create the folder");
    let mut kept = Settings::default();
    kept.game_folder = Some(home.game_folder("my-game"));
    kept.game_exe = Some(home.exe("my-game/game.exe"));
    keep(&home, &kept);
    let mut run = Run::start(&home, &FakeCheck::default());
    let ready = run.until("ready", |screen| screen.stage == Stage::Ready);
    assert_eq!(ready.more.folders.extra, []);
    run.handle(Event::AddExtraFolder);
    run.until("the box", |screen| {
        screen
            .more
            .folders
            .typing
            .as_ref()
            .is_some_and(|(folder, _)| *folder == FolderBox::Extra)
    });
    let typed = home.root.join("around/../shots");
    run.handle(Event::TypedFolder(FolderBox::Extra, typed));
    let shown = run.until("the extra folder judged", |screen| {
        screen.more.folders.extra.len() == 1
            && (screen.stage == Stage::Ready || screen.more.folders.extra[0].problem.is_some())
    });
    assert_eq!(shown.more.folders.extra[0].path, shots);
    assert_eq!(shown.more.folders.extra[0].problem, None);
    assert_eq!(shown.more.folders.typing, None);
    assert_eq!(
        home.settings().extra_folders,
        [ExtraFolder::new(shots, false)]
    );
}

/// The portal's question for a folder, starting in `start_in`.
fn folder_asked(title: &str, start_in: Option<&Path>) -> Asked {
    Asked {
        method: "OpenFile".to_owned(),
        title: title.to_owned(),
        directory: true,
        current_folder: start_in
            .map(|folder| [folder.as_os_str().as_encoded_bytes(), b"\0"].concat()),
        current_name: None,
        filters: Vec::new(),
    }
}

/// The page says that a data folder chosen meanwhile was not saved, and still does once the
/// settings open on the one before.
#[test]
fn change_writes_no_settings_another_launcher_holds() {
    let home = Home::new("held-settings");
    let other = State::open(home.folders()).expect("another launcher's claim");
    let chosen = home.root.join("chosen");
    fs::create_dir_all(&chosen).expect("create the chosen folder");
    let asks_again = Setup {
        clock: SystemTime::now,
        ..Setup::default()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), asks_again);
    let held = run.until("held", |screen| matches!(screen.stage, Stage::Blocked(_)));
    run.handle(Event::TypedFolder(FolderBox::Data, chosen));
    run.handle(Event::Allow(Access::Network, true));
    let shown = run.until("the switch moved", |screen| {
        screen.allowed.contains(&Access::Network)
    });
    assert_eq!(shown.stage, held.stage);
    assert_eq!(
        shown.more.folders.data_folder_problem.as_deref(),
        Some(DATA_FOLDER_NOT_SAVED)
    );
    assert!(
        !home.folders().config.join("settings.json").exists(),
        "a settings file was written beside another launcher"
    );
    drop(other);
    let shown = run.until("open", |screen| {
        !matches!(screen.stage, Stage::Blocked(_) | Stage::Checking)
    });
    assert_eq!(
        shown.more.folders.data_folder_problem.as_deref(),
        Some(DATA_FOLDER_NOT_SAVED)
    );
    assert_eq!(home.settings().data_folder, None);
}

/// A window that read the settings waits for another data folder, and by then the file cannot be
/// read: the choice writes nothing over it and moves nothing, and is saved once it reads again.
#[test]
fn a_data_folder_chosen_while_the_settings_cannot_be_read_leaves_the_file() {
    let home = Home::new("choice-over-unread-settings");
    let file = home.folders().config.join("settings.json");
    let refused = home.file("a-file", b"in the way");
    let chosen = home.root.join("chosen");
    fs::create_dir_all(&chosen).expect("create the chosen folder");
    let mut kept = Settings::default();
    kept.hdr = true;
    kept.data_folder = Some(refused);
    keep(&home, &kept);
    let good = fs::read(&file).expect("read the settings");
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("refused", |screen| {
        screen.stage == Stage::Blocked(D2.to_owned())
    });
    let half = &good[..good.len() / 2];
    for (bytes, mode) in [(half, 0o600), (&good[..], 0o000)] {
        fs::write(&file, bytes).expect("change the settings");
        fs::set_permissions(&file, fs::Permissions::from_mode(mode)).expect("change the mode");
        run.handle(Event::TypedFolder(FolderBox::Data, chosen.clone()));
        run.until("not saved", |screen| {
            screen.more.folders.data_folder_problem.as_deref() == Some(DATA_FOLDER_NOT_SAVED)
        });
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("give the mode back");
        assert!(
            fs::read(&file).expect("read it") == bytes,
            "{mode:o}: written"
        );
        assert!(!file.with_file_name("settings.json.unreadable").exists());
        fs::write(&file, &good).expect("give the settings back");
        // Asks again, which says the refusal alone.
        run.launcher.came_to_front();
        run.until("refused again", |screen| {
            screen.more.folders.data_folder_problem.as_deref() == Some(D2)
        });
    }
    run.handle(Event::TypedFolder(FolderBox::Data, chosen.clone()));
    run.until("the new data folder", |screen| {
        screen.more.folders.data_folder.as_ref() == Some(&chosen)
    });
    kept.data_folder = Some(chosen);
    assert_eq!(home.settings(), kept);
}

#[test]
fn change_over_a_settings_file_that_cannot_be_read_keeps_that_file_aside() {
    let home = Home::new("unreadable-settings");
    let config = home.folders().config;
    fs::create_dir_all(&config).expect("create the settings folder");
    fs::write(config.join("settings.json"), "not settings").expect("write the settings");
    // The recommended data folder is a file.
    fs::write(home.folders().data, "a file").expect("put a file in its place");
    let chosen = home.root.join("chosen");
    fs::create_dir_all(&chosen).expect("create the chosen folder");
    let (mut run, _bus, _asked) = with_portal(&home, &[&chosen]);
    run.until("refused", |screen| {
        screen.stage == Stage::Blocked(D2.to_owned())
    });
    run.handle(Event::ChooseDataFolder);
    let shown = run.until("the new data folder", |screen| {
        screen.more.folders.data_folder.as_deref() == Some(chosen.as_path())
    });
    assert_eq!(shown.stage, Stage::Ready);
    assert_eq!(shown.more.folders.data_folder_problem, None);
    assert_eq!(home.settings().data_folder, Some(chosen));
    assert_eq!(
        fs::read(config.join("settings.json.unreadable")).expect("the file kept aside"),
        b"not settings"
    );
}

#[test]
fn a_choice_that_cannot_be_saved_says_so_beside_the_data_folder_and_keeps_the_one_in_use() {
    let home = Home::new("choice-not-saved");
    let chosen = home.root.join("chosen");
    fs::create_dir_all(&chosen).expect("create the chosen folder");
    let (mut run, _bus, _asked) = with_portal(&home, &[&chosen]);
    let before = checked(&mut run);
    // In the way of the settings file's new copy, as a full disk would be.
    let blocker = home.folders().config.join("settings.json.tmp");
    fs::create_dir_all(blocker.join("in-the-way")).expect("block the save");
    run.handle(Event::ChooseDataFolder);
    let shown = run.until("not saved", |screen| {
        screen.more.folders.data_folder_problem.as_deref() == Some(DATA_FOLDER_NOT_SAVED)
    });
    assert_eq!(shown.more.folders.data_folder, Some(home.folders().data));
    assert_eq!(shown.stage, before.stage);
    assert!(
        run.log
            .lock()
            .expect("the log")
            .iter()
            .any(|line| line.starts_with("saving the settings: ")),
        "the save's error goes to the log"
    );
    fs::remove_dir_all(&blocker).expect("free the way");
    // The next change that is saved keeps the data folder in use.
    run.handle(Event::ProtonSwitch(ProtonSwitch::Hdr, true));
    run.until("saved", |screen| {
        screen.more.proton.on.contains(&ProtonSwitch::Hdr)
    });
    let settings = home.settings();
    assert_eq!((settings.data_folder, settings.hdr), (None, true));
}

#[test]
fn a_choice_after_a_refused_start_that_cannot_be_saved_says_so_beside_the_data_folder() {
    let home = Home::new("refused-choice-not-saved");
    // The recommended data folder is a file.
    fs::write(home.folders().data, "a file").expect("put a file in its place");
    let chosen = home.root.join("chosen");
    fs::create_dir_all(&chosen).expect("create the chosen folder");
    let (mut run, _bus, _asked) = with_portal(&home, &[&chosen]);
    run.until("refused", |screen| {
        screen.stage == Stage::Blocked(D2.to_owned())
    });
    let blocker = home.folders().config.join("settings.json.tmp");
    fs::create_dir_all(blocker.join("in-the-way")).expect("block the save");
    run.handle(Event::ChooseDataFolder);
    let shown = run.until("not saved", |screen| {
        screen.more.folders.data_folder_problem.as_deref() == Some(DATA_FOLDER_NOT_SAVED)
    });
    assert_eq!(shown.more.folders.data_folder, Some(home.folders().data));
    assert_eq!(shown.stage, Stage::Blocked(D2.to_owned()));
    fs::remove_dir_all(&blocker).expect("free the way");
    assert!(!home.folders().config.join("settings.json").exists());
}

#[test]
fn a_data_folder_another_launcher_uses_is_refused_beside_the_row() {
    let home = Home::new("data-folder-in-use");
    let chosen = home.root.join("theirs");
    let mut theirs = Settings::default();
    theirs.game_folder = Some(home.game_folder("their-game"));
    theirs.game_exe = Some(home.exe("their-game/game.exe"));
    theirs
        .save(&home.root.join("their-config"))
        .expect("the other launcher's settings");
    let mut other = State::open(sixstar::engine::state::Folders {
        config: home.root.join("their-config"),
        data: chosen.clone(),
    })
    .expect("another launcher on its own settings");
    let other = other.judge().expect("the other launcher uses the folder");
    let (mut run, _bus, _asked) = with_portal(&home, &[&chosen]);
    checked(&mut run);
    run.handle(Event::ChooseDataFolder);
    let in_use = "Another SixStar window is already open.";
    let shown = run.until("refused", |screen| {
        screen.more.folders.data_folder_problem.as_deref() == Some(in_use)
    });
    assert_eq!(shown.more.folders.data_folder, Some(home.folders().data));
    assert_eq!(shown.stage, Stage::Ready);
    assert_eq!(home.settings().data_folder, None);
    drop(other);
}

#[test]
fn choosing_the_recommended_data_folder_keeps_it_the_recommended_one() {
    let home = Home::new("recommended-chosen");
    // The refusal of the first choice goes once the second one is taken in.
    let file = home.file("a-file", b"text");
    let (mut run, _bus, _asked) = with_portal(&home, &[&file, &home.folders().data]);
    checked(&mut run);
    run.handle(Event::ChooseDataFolder);
    run.until("refused", |screen| {
        screen.more.folders.data_folder_problem.as_deref() == Some(D2)
    });
    run.handle(Event::ChooseDataFolder);
    let shown = run.until("the recommended one", |screen| {
        screen.more.folders.data_folder_problem.is_none()
    });
    assert!(!shown.more.folders.changed);
    assert_eq!(shown.more.folders.data_folder, Some(home.folders().data));
    assert_eq!(home.settings().data_folder, None);
}

#[test]
fn add_folder_adds_a_read_only_folder_once() {
    let home = Home::new("add-folder");
    let shots = home.root.join("shots");
    let music = home.root.join("music");
    for folder in [&shots, &music] {
        fs::create_dir_all(folder).expect("create the folder");
    }
    let (mut run, _bus, asked) = with_portal(&home, &[&shots, &music]);
    checked(&mut run);
    let asked_for = || {
        asked
            .recv_timeout(Duration::from_secs(10))
            .expect("the portal was asked")
    };
    run.handle(Event::AddExtraFolder);
    assert_eq!(asked_for(), folder_asked("Extra folders", None));
    run.until("one added", |screen| screen.more.folders.extra.len() == 1);
    run.handle(Event::TypedFolder(FolderBox::Extra, shots.clone()));
    // The next one starts where the last one added lies.
    run.handle(Event::AddExtraFolder);
    assert_eq!(asked_for(), folder_asked("Extra folders", Some(&home.root)));
    let shown = run.until("both added", |screen| screen.more.folders.extra.len() == 2);
    let folders: Vec<(PathBuf, bool, Option<String>)> = shown
        .more
        .folders
        .extra
        .into_iter()
        .map(|folder| (folder.path, folder.writable, folder.problem))
        .collect();
    assert_eq!(
        folders,
        [(shots.clone(), false, None), (music.clone(), false, None)]
    );
    assert_eq!(
        home.settings().extra_folders,
        [
            ExtraFolder::new(shots, false),
            ExtraFolder::new(music, false)
        ]
    );
}

/// Where no chooser opens, both folders are typed, and judged as chosen ones are.
#[test]
fn without_a_portal_the_folders_are_typed_and_judged_as_chosen_ones() {
    const NO_CHOOSER: &str =
        "The file chooser needs xdg-desktop-portal. Until it's installed, type the path.";
    let home = Home::new("typed-folders");
    let (chosen, shots) = (home.root.join("bigger-disk"), home.root.join("shots"));
    for folder in [&chosen, &shots] {
        fs::create_dir_all(folder).expect("create the folder");
    }
    let mut run = Run::start(&home, &FakeCheck::default());
    checked(&mut run);
    let opens = |run: &mut Run, choose: Event, folder| {
        run.handle(choose);
        run.until("the box", |screen| {
            screen.more.folders.typing == Some((folder, NO_CHOOSER.to_owned()))
        });
    };

    for (typed, sentence) in [
        ("bigger-disk".into(), D1),
        (home.file("a-file", b"text"), D2),
        (home.root.join("bigger-di"), D6),
    ] {
        opens(&mut run, Event::ChooseDataFolder, FolderBox::Data);
        run.handle(Event::TypedFolder(FolderBox::Data, typed));
        let shown = run.until("the refusal", |screen| {
            screen.more.folders.typing.is_none()
                && screen.more.folders.data_folder_problem.is_some()
        });
        assert_eq!(
            shown.more.folders.data_folder_problem.as_deref(),
            Some(sentence)
        );
        assert_eq!(shown.more.folders.data_folder, Some(home.folders().data));
    }

    opens(&mut run, Event::ChooseDataFolder, FolderBox::Data);
    run.handle(Event::TypedFolder(FolderBox::Data, chosen.clone()));
    let shown = run.until("the new data folder", |screen| {
        screen.more.folders.data_folder.as_deref() == Some(chosen.as_path())
    });
    assert_eq!(shown.more.folders.data_folder_problem, None);
    assert_eq!(home.settings().data_folder, Some(chosen));

    opens(&mut run, Event::AddExtraFolder, FolderBox::Extra);
    run.handle(Event::StopTypingFolder(FolderBox::Extra));
    let shown = run.until("the closed box", |screen| {
        screen.more.folders.typing.is_none()
    });
    assert_eq!(shown.more.folders.extra, []);
    opens(&mut run, Event::AddExtraFolder, FolderBox::Extra);
    run.handle(Event::TypedFolder(FolderBox::Extra, shots.clone()));
    let shown = run.until("the extra folder", |screen| {
        !screen.more.folders.extra.is_empty()
    });
    assert_eq!(shown.more.folders.typing, None);
    assert_eq!(
        home.settings().extra_folders,
        [ExtraFolder::new(shots, false)]
    );
}

/// Half a path that is left names no folder. It is not made and used in place of the one in use, and
/// the refusal goes with the next good folder. The one the settings name and the recommended one are
/// good before they are made.
#[test]
fn a_typed_data_folder_that_is_not_there_is_refused_and_the_one_in_use_stays() {
    let home = Home::new("typed-missing-folder");
    let recommended = home.folders().data;
    let (named, chosen) = (home.root.join("bigger-disk"), home.root.join("other-disk"));
    let half = home.root.join("bigger-di");
    fs::create_dir_all(&chosen).expect("create the chosen folder");
    let mut kept = Settings::default();
    kept.data_folder = Some(named.clone());
    keep(&home, &kept);
    // A desktop with a chooser, for the one step that chooses.
    let (mut run, _bus, _asked) = with_portal(&home, &[&chosen]);
    run.until("Play", |screen| screen.stage == Stage::Ready);

    let by_box = |folder: &Path| Event::TypedFolder(FolderBox::Data, folder.to_owned());
    for (in_use, good, taken) in [
        (&named, by_box(&named), &named),
        (&named, Event::ChooseDataFolder, &chosen),
        (&chosen, by_box(&recommended), &recommended),
        (&recommended, by_box(&chosen), &chosen),
    ] {
        run.handle(by_box(&half));
        let shown = run.until("the refusal", |screen| {
            screen.more.folders.data_folder_problem.is_some()
        });
        assert_eq!(shown.more.folders.data_folder_problem.as_deref(), Some(D6));
        // What the box starts from when it is opened again.
        assert_eq!(shown.more.folders.data_folder.as_ref(), Some(in_use));
        let in_file = |folder: &PathBuf| (folder != &recommended).then(|| folder.clone());
        assert_eq!(home.settings().data_folder, in_file(in_use));
        assert!(!half.exists(), "half a path was made");
        run.until("Play as before", |screen| screen.stage == Stage::Ready);

        run.handle(good);
        let shown = run.until("the good folder", |screen| {
            screen.more.folders.data_folder_problem.is_none()
        });
        assert_eq!(shown.more.folders.data_folder.as_ref(), Some(taken));
        assert_eq!(home.settings().data_folder, in_file(taken));
    }
}

#[test]
fn extra_folders_the_sandbox_would_refuse_say_why_before_the_start() {
    let home = Home::new("refused-extra");
    let game = home.game_folder("my-game");
    let exe = home.exe("my-game/game.exe");
    let locked = folder_with_mode(&home.root.join("locked"), 0o000);
    let music = home.root.join("music");
    fs::create_dir_all(&music).expect("create a folder");
    let around = home.root.join("around");
    let store = home.folders().data.join("save-store");
    fs::create_dir_all(&store).expect("create the save store");
    let mut kept = Settings::default();
    kept.game_folder = Some(game.clone());
    kept.game_exe = Some(exe);
    kept.extra_folders = vec![
        ExtraFolder::new("shots".into(), false),
        ExtraFolder::new(home.root.join("unplugged"), false),
        ExtraFolder::new(locked.join("inner"), false),
        ExtraFolder::new(home.root.clone(), false),
        ExtraFolder::new(home.folders().config, false),
        ExtraFolder::new(store.clone(), false),
        ExtraFolder::new("/etc".into(), false),
        ExtraFolder::new(around.clone(), true),
        ExtraFolder::new(music, false),
    ];
    keep(&home, &kept);
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("the extra folders judged", |screen| {
        screen.stage != Stage::Checking
            && screen
                .more
                .folders
                .extra
                .iter()
                .any(|folder| folder.problem.is_some())
    });
    let root = home.root.display();
    let problems: Vec<Option<String>> = shown
        .more
        .folders
        .extra
        .iter()
        .map(|folder| folder.problem.clone())
        .collect();
    assert_eq!(
        problems,
        [
            Some("shots isn't a full path. It must start with /.".to_owned()),
            Some(format!("{root}/unplugged not found.")),
            Some(format!("Can't open {root}/locked/inner.")),
            Some(format!(
                "{root} would expose your whole home folder to the game. Choose a subfolder."
            )),
            Some(format!(
                "{root}/config would expose SixStar's settings to the game. Choose a subfolder."
            )),
            Some(format!(
                "{} would expose your saves and backups to the game. Choose a subfolder.",
                store.display()
            )),
            Some("/etc would expose system files to the game. Choose a subfolder.".to_owned()),
            Some(format!(
                "Writable folder {} overlaps {}. Make it read-only, or choose folders that don't \
                 overlap.",
                around.display(),
                game.display()
            )),
            None,
        ]
    );
    assert_eq!(shown.stage, Stage::Blocked(EXTRA_FOLDER_TO_FIX.to_owned()));

    // Without the sandbox the game sees every folder anyway.
    run.handle(Event::SandboxOff(true));
    let shown = run.until("sandbox off", |screen| screen.more.advanced.sandbox_off);
    assert!(
        shown
            .more
            .folders
            .extra
            .iter()
            .all(|folder| folder.problem.is_none())
    );
    assert_eq!(shown.stage, Stage::Ready);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).expect("open it again");
}

/// A picked extra folder whose path or link target holds a colon is refused where it is picked,
/// sandbox on or off, and a link's sentence names the target that holds the colon.
#[test]
fn an_extra_folder_with_a_colon_is_refused_where_it_is_picked_sandbox_on_or_off() {
    let home = Home::new("colon-extra");
    let target = home.root.join("disk:1/shots");
    fs::create_dir_all(&target).expect("make the folder");
    let link = home.root.join("shots");
    symlink(&target, &link).expect("link the folder");
    let mut kept = Settings::default();
    kept.sandbox_off = true;
    keep(&home, &kept);
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("Play", |screen| screen.stage == Stage::Ready);
    let sentence = |path: &Path| {
        format!(
            "{} holds a colon. Choose a different folder.",
            path.display()
        )
    };

    // With the sandbox off, a link to a target that holds the colon names that target.
    run.handle(Event::TypedFolder(FolderBox::Extra, link));
    let shown = run.until("refused", |screen| {
        screen
            .more
            .folders
            .extra
            .first()
            .is_some_and(|folder| folder.problem.is_some())
    });
    assert_eq!(
        shown.more.folders.extra[0].problem.as_deref(),
        Some(sentence(&target).as_str())
    );
    assert_eq!(shown.stage, Stage::Blocked(EXTRA_FOLDER_TO_FIX.to_owned()));
    assert!(shown.more.advanced.sandbox_off);

    // With the sandbox on, the same folder is refused the same way.
    run.handle(Event::RemoveExtraFolder(0));
    run.until("removed", |screen| {
        screen.more.folders.extra.is_empty() && screen.stage == Stage::Ready
    });
    run.handle(Event::SandboxOff(false));
    run.until("sandbox on", |screen| !screen.more.advanced.sandbox_off);
    run.handle(Event::TypedFolder(FolderBox::Extra, target.clone()));
    let shown = run.until("refused", |screen| {
        screen
            .more
            .folders
            .extra
            .first()
            .is_some_and(|folder| folder.problem.is_some())
    });
    assert_eq!(
        shown.more.folders.extra[0].problem.as_deref(),
        Some(sentence(&target).as_str())
    );
    assert_eq!(shown.stage, Stage::Blocked(EXTRA_FOLDER_TO_FIX.to_owned()));
}

#[test]
fn an_extra_folder_on_a_drive_plugged_in_later_is_judged_again_at_the_front() {
    let home = Home::new("unplugged");
    let drive = home.root.join("drive/films");
    let mut kept = Settings::default();
    kept.extra_folders = vec![ExtraFolder::new(drive.clone(), false)];
    keep(&home, &kept);
    let mut run = Run::start(&home, &FakeCheck::default());
    run.until("refused", |screen| {
        screen.stage == Stage::Blocked(EXTRA_FOLDER_TO_FIX.to_owned())
            && screen.more.folders.extra[0].problem.is_some()
    });

    fs::create_dir_all(&drive).expect("plug the drive in");
    run.launcher.came_to_front();
    // Until the folders are judged again, the stage says it checks.
    run.until("taken", |screen| {
        screen.stage == Stage::Ready && screen.more.folders.extra[0].problem.is_none()
    });
}

#[test]
fn the_folder_of_the_run_logs_may_be_shown_but_not_written() {
    let home = Home::new("logs-folder");
    // The data folder's logs, where the start puts the run log it lets the game write.
    let logs = home.folders().data.join("logs");
    fs::create_dir_all(&logs).expect("make the folder of the run logs");
    let mut kept = Settings::default();
    kept.extra_folders = vec![ExtraFolder::new(logs.clone(), true)];
    keep(&home, &kept);
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("refused", |screen| {
        screen.stage != Stage::Checking && screen.more.folders.extra[0].problem.is_some()
    });
    let logs_shown = logs.display();
    assert_eq!(
        shown.more.folders.extra[0].problem,
        Some(format!(
            "Writable folder {logs_shown} overlaps {logs_shown}. Make it read-only, or choose \
             folders that don't overlap."
        ))
    );
    assert_eq!(shown.stage, Stage::Blocked(EXTRA_FOLDER_TO_FIX.to_owned()));

    run.handle(Event::ExtraWritable(0, false));
    // Until the folders are judged again, the stage says it checks.
    let shown = run.until("taken", |screen| {
        !screen.more.folders.extra[0].writable
            && screen.more.folders.extra[0].problem.is_none()
            && screen.stage != Stage::Checking
    });
    assert_eq!(shown.stage, Stage::Ready);
}

#[test]
fn the_folder_of_the_wayland_session_is_refused_before_the_start() {
    // Short names: a socket's path holds about a hundred bytes.
    let home = Home::new("wl");
    let session = home.root.join("s");
    fs::create_dir_all(&session).expect("create the session's folder");
    let socket = session.join("wayland-0");
    let _listening = std::os::unix::net::UnixListener::bind(&socket).expect("a socket");
    let mut kept = Settings::default();
    kept.extra_folders = vec![ExtraFolder::new(session.clone(), false)];
    keep(&home, &kept);
    let check = FakeCheck {
        wayland: Some(socket),
        ..FakeCheck::default()
    };
    let mut run = Run::start(&home, &check);
    let shown = run.until("refused", |screen| {
        screen.more.folders.extra[0].problem.is_some()
    });
    assert_eq!(
        shown.more.folders.extra[0].problem,
        Some(format!(
            "{} would expose system files to the game. Choose a subfolder.",
            session.display()
        ))
    );
}

/// A Proton's folder as GE-Proton's releases lay it out; `runtime` is the runtime its manifest
/// asks for, none for a folder without one.
pub(crate) fn proton(folder: &Path, runtime: Option<&str>) {
    fs::create_dir_all(folder).expect("create a Proton's folder");
    fs::write(folder.join("proton"), "#!/usr/bin/env python3\n").expect("write its script");
    if let Some(runtime) = runtime {
        fs::write(
            folder.join("toolmanifest.vdf"),
            format!(
                "\"manifest\"\n{{\n  \"version\" \"2\"\n  \"commandline\" \"/proton %verb%\"\n  \
                 \"require_tool_appid\" \"{runtime}\"\n  \"use_sessions\" \"1\"\n}}\n"
            ),
        )
        .expect("write its manifest");
    }
}

/// The runtime GE-Proton 11 asks for, which SixStar brings, and the one older releases ask for.
pub(crate) const STEAM_RUNTIME_4: &str = "4183110";
pub(crate) const STEAM_RUNTIME_3: &str = "1628350";

#[test]
fn installed_ge_protons_are_listed_and_an_older_one_cannot_be_picked() {
    let home = Home::new("installed-protons");
    let steam = home.root.join(".local/share/Steam/compatibilitytools.d");
    let link = home.root.join(".steam/root/compatibilitytools.d");
    proton(&steam.join("GE-Proton11-17"), Some(STEAM_RUNTIME_4));
    proton(&steam.join("GE-Proton10-4"), Some(STEAM_RUNTIME_3));
    // Before 10-4 by its numbers, after it by its letters.
    proton(&steam.join("GE-Proton9-27"), Some(STEAM_RUNTIME_3));
    // A folder left half unpacked, and a tool that is no GE-Proton.
    proton(&steam.join("GE-Proton11-1"), None);
    proton(&steam.join("Luxtorpeda"), Some(STEAM_RUNTIME_4));
    proton(&link.join("GE-Proton11-20"), Some(STEAM_RUNTIME_4));
    // The same build, through a link in the other folder.
    symlink(steam.join("GE-Proton11-17"), link.join("GE-Proton11-17")).expect("link a build");
    // The one in use was removed since.
    let gone = home.root.join("GE-Proton11-9");
    let mut kept = Settings::default();
    kept.proton = Proton::installed(gone);
    keep(&home, &kept);

    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("the builds listed", |screen| {
        screen.more.proton.builds.len() > 2
    });
    let builds: Vec<(&str, Option<&str>)> = shown.more.proton.builds[1..]
        .iter()
        .map(|build| (build.name.as_str(), build.refused.as_deref()))
        .collect();
    assert_eq!(
        builds,
        [
            ("GE-Proton11-20", None),
            ("GE-Proton11-17", None),
            (
                "GE-Proton10-4",
                Some(
                    "GE-Proton 10-4 needs an unsupported older runtime. Pick GE-Proton 11 or newer."
                )
            ),
            (
                "GE-Proton9-27",
                Some(
                    "GE-Proton 9-27 needs an unsupported older runtime. Pick GE-Proton 11 or newer."
                )
            ),
            (
                "GE-Proton11-9",
                Some("GE-Proton11-9 not found. Pick another version.")
            ),
        ]
    );
    assert_eq!(shown.more.proton.builds[0].refused, None);
    assert_eq!(shown.more.proton.chosen, 5);

    run.handle(Event::PickProton(2));
    let shown = run.until("picked", |screen| screen.more.proton.chosen == 2);
    assert_eq!(
        home.settings().proton,
        Proton::installed(steam.join("GE-Proton11-17"))
    );
    assert_eq!(shown.more.updates.proton.as_deref(), Some("GE-Proton11-17"));

    // The older one is shown with why, and the one picked before stays in use.
    run.handle(Event::PickProton(3));
    let shown = run.until("shown", |screen| screen.more.proton.chosen == 3);
    assert_eq!(
        home.settings().proton,
        Proton::installed(steam.join("GE-Proton11-17"))
    );
    assert_eq!(shown.more.updates.proton.as_deref(), Some("GE-Proton11-17"));
    run.handle(Event::PickProton(5));
    run.until("shown", |screen| screen.more.proton.chosen == 5);
    assert_eq!(
        home.settings().proton,
        Proton::installed(steam.join("GE-Proton11-17"))
    );
    // Back on the page later, the picker shows the build in use again.
    for leave in [
        Event::Back,
        Event::ShowSection(Section::Folders),
        Event::OpenLogs,
    ] {
        run.handle(Event::OpenSettings);
        run.handle(Event::ShowSection(Section::Proton));
        run.handle(Event::PickProton(3));
        run.until("shown", |screen| screen.more.proton.chosen == 3);
        run.handle(leave.clone());
        let shown = run.until("left", |screen| screen.more.proton.chosen == 2);
        assert_eq!(
            shown.more.proton.builds[shown.more.proton.chosen].name, "GE-Proton11-17",
            "{leave:?}"
        );
    }

    run.handle(Event::PickProton(0));
    run.until("tested", |screen| screen.more.proton.chosen == 0);
    assert_eq!(home.settings().proton, Proton::tested());
}

#[test]
fn an_installed_proton_whose_path_holds_a_colon_cannot_be_picked() {
    let home = Home::new("colon-proton");
    let steam = home.root.join(".local/share/Steam/compatibilitytools.d");
    proton(&steam.join("GE-Proton11-17"), Some(STEAM_RUNTIME_4));
    let bad = steam.join("GE-Proton11-20:bad");
    proton(&bad, Some(STEAM_RUNTIME_4));
    let real_bad = fs::canonicalize(&bad).expect("the folder");
    let real_good = fs::canonicalize(steam.join("GE-Proton11-17")).expect("the folder");
    let sentence = format!(
        "{} holds a colon. Move it, or pick another Proton.",
        real_bad.display()
    );

    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("listed", |screen| screen.more.proton.builds.len() == 3);
    assert_eq!(shown.more.proton.builds[1].name, "GE-Proton11-20:bad");
    assert_eq!(
        shown.more.proton.builds[1].refused.as_deref(),
        Some(sentence.as_str())
    );

    // Picking it shows why beside it, and the tested Proton stays in use.
    run.handle(Event::PickProton(1));
    let shown = run.until("shown", |screen| screen.more.proton.chosen == 1);
    assert_eq!(
        shown.more.proton.builds[1].refused.as_deref(),
        Some(sentence.as_str())
    );
    assert_eq!(home.settings().proton, Proton::tested());

    run.handle(Event::PickProton(2));
    run.until("picked", |screen| screen.more.proton.chosen == 2);
    assert_eq!(home.settings().proton, Proton::installed(real_good));
}

#[test]
fn a_build_steam_lists_through_a_link_of_another_name_is_listed() {
    let home = Home::new("proton-link-name");
    let unpacked = home.root.join("protons/unpacked-here");
    proton(&unpacked, Some(STEAM_RUNTIME_4));
    let steam = home.root.join(".local/share/Steam/compatibilitytools.d");
    fs::create_dir_all(&steam).expect("create Steam's folder");
    symlink(&unpacked, steam.join("GE-Proton11-20")).expect("link the build");
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = run.until("listed", |screen| screen.more.proton.builds.len() == 2);
    assert_eq!(shown.more.proton.builds[1].name, "unpacked-here");
    assert_eq!(shown.more.proton.builds[1].refused, None);
    run.handle(Event::PickProton(1));
    run.until("picked", |screen| screen.more.proton.chosen == 1);
    assert_eq!(home.settings().proton, Proton::installed(unpacked));
}

#[test]
fn a_change_that_cannot_be_saved_says_so_beside_its_control() {
    let home = Home::new("unsaved");
    let mut run = Run::start(&home, &FakeCheck::default());
    checked(&mut run);
    // In the way of the settings file's new copy, as a full disk would be.
    let blocker = home.folders().config.join("settings.json.tmp");
    fs::create_dir_all(blocker.join("in-the-way")).expect("block the save");

    run.handle(Event::ProtonSwitch(ProtonSwitch::Ntsync, false));
    let shown = run.until("not saved", |screen| screen.more.unsaved.is_some());
    assert_eq!(shown.more.unsaved, Some(Spot::Switch(ProtonSwitch::Ntsync)));
    // The change holds until the launcher closes.
    assert!(!shown.more.proton.on.contains(&ProtonSwitch::Ntsync));
    assert_eq!(shown.stage, Stage::Advised(D11.to_owned()));

    run.handle(Event::DailyCheck(false));
    let shown = run.until("not saved", |screen| {
        screen.more.unsaved == Some(Spot::DailyCheck)
    });
    assert!(!shown.more.updates.daily);

    fs::remove_dir_all(&blocker).expect("free the way");
    run.handle(Event::ProtonSwitch(ProtonSwitch::Hdr, true));
    let shown = run.until("saved", |screen| screen.more.unsaved.is_none());
    assert_eq!(shown.stage, Stage::Ready);
    let settings = home.settings();
    assert_eq!(
        (settings.ntsync, settings.hdr, settings.daily_update_check),
        (false, true, false)
    );
}
