//! Only the computer report is supplied. The guard, setup, actual launch, exit and records are the
//! same as the command's. Nothing in the production command looks for a fixture or environment flag.

#![expect(
    clippy::unwrap_used,
    reason = "fixture failures must fail the command probe"
)]

use std::process::ExitCode;
use std::{fs, io};

use sixstar::engine::hardware::{Maker, Needs, Report, Sandbox};
use sixstar::engine::list::Lists;
use sixstar::engine::saves::{Kind, Saves};
use sixstar::engine::state::{Folders, Settings, State};

use super::fixture::Fixture;
use super::{Changes, Planned, play_to_end, tests};

fn folders(fixture: &Fixture) -> Folders {
    Folders {
        data: fixture.data(),
        config: fixture.path("home/.config/sixstar"),
    }
}

fn plan(fixture: &Fixture, play: bool, bench: Option<&Changes>) -> Result<Planned, String> {
    let ask = |needs: &Needs| {
        assert_eq!(needs.sandbox, Sandbox::Off);
        assert_eq!(needs.data_folder, fixture.data());
        let card = tests::card("Mountain", Maker::Amd, 16_384);
        Report {
            cards: vec![card.clone()],
            card: Some(card),
            ..tests::report(Vec::new())
        }
    };
    tests::plan_on(fixture, play, bench, Lists::open, ask)
}

fn setup(automatic: bool, body: &str) -> Fixture {
    let fixture = Fixture::new();
    fixture.set_up(body);
    let mut settings = Settings::default();
    settings.game_folder = Some(fixture.path("disk/Game Folder"));
    settings.game_exe = Some(fixture.path("disk/Game Folder/game.exe"));
    settings.sandbox_off = true;
    settings.automatic_backups = automatic;
    settings.daily_update_check = false;
    fixture.write_settings(&settings);
    fs::create_dir_all(fixture.path("data/game/data/00000000/saves")).unwrap();
    fs::write(
        fixture.path("data/game/data/00000000/saves/slot"),
        b"before",
    )
    .unwrap();
    fixture
}

fn backups(fixture: &Fixture) -> Vec<(Kind, Vec<u8>)> {
    let mut state = State::open(folders(fixture)).unwrap();
    let saves = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    saves
        .list()
        .unwrap()
        .into_iter()
        .map(|backup| {
            (
                backup.kind,
                fs::read(backup.contents().join("saves/slot")).unwrap(),
            )
        })
        .collect()
}

#[test]
fn print_and_bench_leave_first_play_protection_intact_even_with_automatic_off() {
    let fixture = setup(
        false,
        "printf after > data/00000000/saves/slot; echo '[larp exited with code 0]'",
    );
    let slot = fixture.path("data/game/data/00000000/saves/slot");
    let played = fixture.path("data/save-store/00000000/played/shared/larp");
    let versions = fixture.path("home/.config/sixstar/updates.json");
    let printed = super::command(
        false,
        |play, bench| plan(&fixture, play, bench),
        |_| panic!("print-start started a game"),
        io::sink(),
        io::sink(),
    );
    assert_eq!(printed, ExitCode::SUCCESS);
    assert_eq!(fs::read(&slot).unwrap(), b"before");
    assert!(!played.try_exists().unwrap());
    assert!(!versions.try_exists().unwrap());
    assert_eq!(backups(&fixture), []);
    let bench = plan(&fixture, true, Some(&Changes::default())).unwrap();
    assert!(!bench.record);
    let (game, signals) = super::start(&bench).unwrap();
    let outcome = super::watch_to_end(game);
    assert_eq!(outcome.ending.verdict, super::Verdict::Ended);
    drop((signals, bench));
    assert_eq!(fs::read(&slot).unwrap(), b"after");
    assert!(!played.try_exists().unwrap());
    assert!(!versions.try_exists().unwrap());
    fs::write(
        fixture.path("data/game/data/00000000/saves/slot"),
        b"before",
    )
    .unwrap();
    assert_eq!(backups(&fixture), []);
    for _ in 0..2 {
        let planned = plan(&fixture, true, None).unwrap();
        assert_eq!(play_to_end(&planned), Ok(0));
        drop(planned);
        assert_eq!(
            backups(&fixture),
            [(Kind::BeforeVersion, b"before".to_vec())]
        );
    }
    assert_eq!(
        fs::read(fixture.path("data/game/data/00000000/saves/slot")).unwrap(),
        b"after"
    );
}

#[test]
fn command_exit_and_crash_store_actual_end_bytes() {
    for (status, code) in [(0, 0), (3, 1)] {
        let fixture = setup(
            true,
            &format!(
                "printf after > data/00000000/saves/slot; echo '[larp exited with code {status}]'; exit {status}"
            ),
        );
        let planned = plan(&fixture, true, None).unwrap();
        assert_eq!(play_to_end(&planned), Ok(code));
        drop(planned);
        assert_eq!(
            backups(&fixture),
            [
                (Kind::AfterGame, b"after".to_vec()),
                (Kind::BeforeVersion, b"before".to_vec()),
            ]
        );
    }
}

#[test]
fn command_stop_protects_the_last_write_before_returning() {
    let fixture = setup(
        true,
        "printf stopped > data/00000000/saves/slot; exec sleep 60",
    );
    let planned = plan(&fixture, true, None).unwrap();
    let slot = fixture.path("data/game/data/00000000/saves/slot");
    let result = super::play_until(&planned, |game| {
        super::fixture::wait_until("the last save", || {
            fs::read(&slot).is_ok_and(|bytes| bytes == b"stopped")
        });
        game.stopper().stop().unwrap();
        super::watch_to_end(game)
    });
    assert_eq!(result, Ok(1));
    drop(planned);
    assert_eq!(
        backups(&fixture),
        [
            (Kind::AfterGame, b"stopped".to_vec()),
            (Kind::BeforeVersion, b"before".to_vec()),
        ]
    );
}

#[test]
fn an_aliased_data_folder_reports_the_same_running_game_without_following_a_lock_link() {
    use std::os::unix::fs::symlink;

    let fixture = setup(true, "exec sleep 60");
    let alias = fixture.path("xdg-data/sixstar");
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    symlink(fixture.data(), &alias).unwrap();
    let planned = plan(&fixture, true, None).unwrap();
    let (game, signals) = super::start(&planned).unwrap();
    let held = super::launch::is_running(&alias);
    game.stop().unwrap();
    drop(game.wait());
    drop((signals, planned));
    assert!(held.unwrap());
    assert!(!super::launch::is_running(&alias).unwrap());
    let lock = fixture.data().join("game.lock");
    let other = fixture.path("other-lock");
    fs::rename(&lock, &other).unwrap();
    symlink(&other, &lock).unwrap();
    super::launch::is_running(&alias).unwrap_err();
    assert_eq!(fs::read_link(lock).unwrap(), other);
}

#[test]
fn failed_first_backup_never_reaches_the_child() {
    let fixture = setup(false, "touch started");
    let planned = plan(&fixture, true, None).unwrap();
    fs::write(fixture.data().join("save-store"), b"occupied").unwrap();
    play_to_end(&planned).unwrap_err();
    assert!(!fixture.path("data/game/started").try_exists().unwrap());
    assert_eq!(
        fs::read(fixture.data().join("save-store")).unwrap(),
        b"occupied"
    );
}

#[test]
fn a_failed_version_copy_stops_the_command_and_a_damaged_backup_does_not() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = setup(false, "touch started; echo '[larp exited with code 0]'");
    let planned = plan(&fixture, true, None).unwrap();
    let release = &planned.release;
    let store = &planned.saves;
    let mut prior = Vec::new();
    for _ in 0..5 {
        prior.insert(0, store.backup(release, Kind::Manual).unwrap().unwrap());
    }
    let oldest = prior[4].contents().join("saves/slot");
    fs::write(&oldest, b"broken").unwrap();
    // The copy can be written and not put among the backups.
    let backups = fixture.path("data/save-store/00000000/backups");
    let allow = |mode| fs::set_permissions(&backups, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o500);
    let played = fixture.path("data/save-store/00000000/played");
    let started = fixture.path("data/game/started");
    for _ in 0..2 {
        store.check().unwrap();
        play_to_end(&planned).unwrap_err();
        assert!(!started.try_exists().unwrap());
        assert!(!played.try_exists().unwrap());
        assert_eq!(store.list().unwrap(), prior);
        assert_eq!(fs::read(&oldest).unwrap(), b"broken");
        assert_eq!(
            fs::read(store.title().join("saves/slot")).unwrap(),
            b"before"
        );
    }
    allow(0o700);
    assert_eq!(play_to_end(&planned), Ok(0));
    assert!(started.is_file());
    let rows = store.list().unwrap();
    assert_eq!(rows[1..], prior[..4]);
    let name = oldest.strip_prefix(&backups).unwrap();
    let aside = backups.with_file_name("set-aside").join(name);
    assert_eq!(fs::read(aside).unwrap(), b"broken");
    assert_eq!(rows[0].kind, Kind::BeforeVersion);
    assert_eq!(&rows[0].build, release);
    assert_eq!(
        fs::read(rows[0].contents().join("saves/slot")).unwrap(),
        b"before"
    );
    assert_eq!(
        serde_json::from_slice::<sixstar::engine::saves::Build>(
            &fs::read(played.join("shared/larp")).unwrap()
        )
        .unwrap(),
        *release
    );
}

#[test]
fn command_rechecks_cleanup_after_planning_and_before_starting() {
    let fixture = setup(
        false,
        "printf played > data/00000000/saves/slot; echo '[larp exited with code 0]'",
    );
    let planned = plan(&fixture, true, None).unwrap();
    let work = fixture.data().join("save-store/00000000/finished");
    fs::create_dir_all(&work).unwrap();
    let slot = fixture.path("data/game/data/00000000/saves/slot");
    let link = work.join("old");
    std::os::unix::fs::symlink(&slot, &link).unwrap();
    play_to_end(&planned).unwrap_err();
    drop(planned);
    for _ in 0..2 {
        assert!(plan(&fixture, true, None).err().is_some());
        assert_eq!(fs::read_link(&link).unwrap(), slot);
        assert_eq!(fs::read(&slot).unwrap(), b"before");
        assert!(!work.with_file_name("played").try_exists().unwrap());
        assert!(!work.with_file_name("backups").try_exists().unwrap());
    }
    fs::remove_file(&link).unwrap();
    let retried = plan(&fixture, true, None).unwrap();
    assert!(!work.try_exists().unwrap());
    assert_eq!(play_to_end(&retried), Ok(0));
    drop(retried);
    assert_eq!(fs::read(slot).unwrap(), b"played");
    assert_eq!(
        backups(&fixture),
        [(Kind::BeforeVersion, b"before".to_vec())]
    );
}

#[test]
fn a_replaced_config_invalidates_the_command_plan_before_protection() {
    let fixture = setup(true, "touch started; echo '[larp exited with code 0]'");
    let planned = plan(&fixture, true, None).unwrap();
    let config = fixture
        .path("disk/Game Folder")
        .join(sixstar::engine::find::CONFIG_FILE);
    let original = fs::read(&config).unwrap();
    fs::write(&config, b"<Game><TitleId>2a</TitleId></Game>").unwrap();
    play_to_end(&planned).unwrap_err();
    assert!(!fixture.path("data/game/started").try_exists().unwrap());
    assert!(!fixture.path("data/save-store").try_exists().unwrap());
    drop(planned);
    fs::write(config, original).unwrap();
    assert_eq!(play_to_end(&plan(&fixture, true, None).unwrap()), Ok(0));
    assert!(fixture.path("data/game/started").is_file());
    // The game changed nothing; the start's own files made the set differ from the copy before
    // its version, so the after-game backup holds the saves as the game left them.
    assert_eq!(
        backups(&fixture),
        [
            (Kind::AfterGame, b"before".to_vec()),
            (Kind::BeforeVersion, b"before".to_vec()),
        ]
    );
}

#[test]
fn private_command_uses_the_selected_set_and_refuses_its_disappearance() {
    let fixture = setup(
        true,
        "printf played > ../save-store/00000000/sets/larp/00000000/saves/slot; \
         echo '[larp exited with code 0]'",
    );
    let mut state = State::open(folders(&fixture)).unwrap();
    let shared = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    let private = shared.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let root = private.root();
    fs::write(private.title().join("saves/slot"), b"own").unwrap();
    drop((state, private, shared));
    let planned = plan(&fixture, true, None).unwrap();
    assert_eq!(
        planned.start.variables[std::ffi::OsStr::new("LARP_DATA_DIR")],
        std::ffi::OsString::from(super::fixture::win(&root))
    );
    assert_eq!(play_to_end(&planned), Ok(0));
    drop(planned);
    assert_eq!(
        backups(&fixture),
        [
            (Kind::AfterGame, b"played".to_vec()),
            (Kind::BeforeVersion, b"own".to_vec()),
        ]
    );
    fs::remove_dir_all(&root).unwrap();
    let refused = plan(&fixture, true, None).err().unwrap();
    assert_eq!(refused, sixstar::engine::saves::Error::Missing.to_string());
    assert!(!root.try_exists().unwrap());
    assert_eq!(
        fs::read(fixture.path("data/game/data/00000000/saves/slot")).unwrap(),
        b"before"
    );
}

/// G-saves: writing larp's files makes no save set look as if it held progress, and the backup
/// before a new version holds the files as the last game left them.
#[test]
fn g_saves_files_are_no_progress_and_a_version_backup_keeps_them_as_the_game_left_them() {
    // A set holding only the launcher's files: no progress, and no backup after the game.
    let fixture = Fixture::new();
    fixture.set_up("echo '[larp exited with code 0]'");
    let mut settings = Settings::default();
    settings.game_folder = Some(fixture.path("disk/Game Folder"));
    settings.game_exe = Some(fixture.path("disk/Game Folder/game.exe"));
    settings.sandbox_off = true;
    settings.automatic_backups = true;
    settings.daily_update_check = false;
    settings.profile = sixstar::engine::state::Profile::named("balanced".to_owned());
    fixture.write_settings(&settings);
    let planned = plan(&fixture, true, None).unwrap();
    assert_eq!(play_to_end(&planned), Ok(0));
    drop(planned);
    assert!(
        fixture
            .path("data/game/data/00000000/settings.ini")
            .is_file()
    );
    assert_eq!(backups(&fixture), [], "no progress, so no backup");
    let mut state = State::open(folders(&fixture)).unwrap();
    let saves = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    assert!(!saves.inspect().unwrap().progress);
    drop((state, saves));

    // A set with progress: the game changes larp's file; the backup before a new version holds
    // the files as the last game left them.
    let fixture = Fixture::new();
    fixture.set_up(
        "mkdir -p data/00000000/saves; \
         printf after > data/00000000/saves/slot; \
         printf 'gamma = 10\\n' >> data/00000000/settings.ini; \
         echo '[larp exited with code 0]'",
    );
    let mut settings = Settings::default();
    settings.game_folder = Some(fixture.path("disk/Game Folder"));
    settings.game_exe = Some(fixture.path("disk/Game Folder/game.exe"));
    settings.sandbox_off = true;
    settings.automatic_backups = false;
    settings.daily_update_check = false;
    settings.profile = sixstar::engine::state::Profile::named("balanced".to_owned());
    fixture.write_settings(&settings);
    let planned = plan(&fixture, true, None).unwrap();
    assert_eq!(play_to_end(&planned), Ok(0));
    drop(planned);
    let left = fs::read_to_string(fixture.path("data/game/data/00000000/settings.ini"))
        .expect("read settings.ini");
    assert!(left.trim_end().ends_with("gamma = 10"), "{left}");
    let mut state = State::open(folders(&fixture)).unwrap();
    let saves = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    let build = sixstar::engine::saves::Build::official("9.9.9");
    let session = saves.before(&build, false).unwrap();
    drop(session);
    let list = saves.list().unwrap();
    let backup = list
        .iter()
        .find(|backup| backup.kind == Kind::BeforeVersion)
        .expect("a backup before the new version");
    let kept = fs::read_to_string(backup.contents().join("settings.ini"))
        .expect("settings.ini in the backup");
    assert_eq!(kept, left, "the files as the last game left them");
}
