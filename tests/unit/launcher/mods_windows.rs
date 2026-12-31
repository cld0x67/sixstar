//! MW-13 to MW-15 on Windows: the first INSTALL asks once and the yes is remembered in the
//! settings, a mod refused for a missing file or helper carries the antivirus line, and the Mods
//! page reads larp's own mods folder when it opens, after a game and when its button is pressed.

use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::digest;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use super::mods::Reply;
use super::{
    Choice, Event, Message, Parts, Portal, PortalError, Told, Worker, test_day, test_person,
};
use crate::engine::builds::{self, InstallError, LookupError, Release, Source};
use crate::engine::fetch::{Archive, Cancel, Conduct, Download};
use crate::engine::find;
use crate::engine::hardware::{
    Card, Driver, DriverId, HeapError, Kind as CardKind, Maker, Needs, Raised, Report, SystemFacts,
};
use crate::engine::launch;
use crate::engine::list::Lists;
use crate::engine::mods::{self, Error, Store};
use crate::engine::setup::SetupError;
use crate::engine::state::{Folders, Settings};
use crate::engine::test_server::Server;
use crate::engine::update::{Replaced, Updates};
use crate::engine::watch::{Ending, Verdict};
use crate::ui::SaveState;
use crate::ui::screen::{ModAction, Stage};
use crate::ui::words::{self, RelaunchWait};

const LIST: &str = include_str!("../../../src/engine/list/built-in.json");
const KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";

/// The folders the line's button opens, as the test's stand-in recorded them.
static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the type of the system's file dialog, which can fail"
)]
fn no_choice(_choice: Choice, _start_in: Option<&Path>) -> Result<Option<PathBuf>, PortalError> {
    Ok(None)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the type of the file manager's opener, which can fail"
)]
fn record_open(folder: &Path) -> Result<(), PortalError> {
    OPENED
        .lock()
        .expect("the opened folders")
        .push(folder.to_owned());
    Ok(())
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the type of the system's file dialog, which can fail"
)]
fn no_open(_folder: &Path) -> Result<(), PortalError> {
    Ok(())
}

fn no_heap(_path: &Path, mebibytes: u32) -> Result<Raised, HeapError> {
    Err(HeapError::Size { mebibytes })
}

fn hash(bytes: &[u8]) -> String {
    let digest = digest::digest(&digest::SHA256, bytes);
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn mod_entry(id: &str, name: &str, bytes: &[u8], needs: &[&str]) -> Value {
    json!({
        "id": id, "name": name, "line": "Warm light", "credits": "Light kit", "licence": "MIT",
        "needs": needs,
        "files": [{"kind": "plain", "size": bytes.len(), "sha256": hash(bytes),
            "addresses": ["https://mods.example/light"], "installed": ["beam.asi"]}]
    })
}

fn helper_entry(id: &str, name: &str, bytes: &[u8]) -> Value {
    json!({
        "id": id, "name": name, "licence": "MIT", "credits": "Hook kit",
        "files": [{"kind": "plain", "size": bytes.len(), "sha256": hash(bytes),
            "addresses": ["https://mods.example/hook"], "installed": ["hook.dll"]}]
    })
}

/// The built-in list with these mods and helpers in it.
fn list_of(config: &Path, mods: &[Value], helpers: &[Value]) -> Lists {
    let mut list: Value = serde_json::from_str(LIST).expect("the built-in list");
    list["mods"] = Value::Array(mods.to_vec());
    list["helpers"] = Value::Array(helpers.to_vec());
    Lists::open_from(config, KEY, &list.to_string()).expect("the test's list")
}

/// The built-in list with these mods, helpers and builds in it.
fn list_of_builds(config: &Path, mods: &[Value], builds: Value) -> Lists {
    let mut list: Value = serde_json::from_str(LIST).expect("the built-in list");
    list["mods"] = Value::Array(mods.to_vec());
    list["helpers"] = Value::Array(Vec::new());
    list["builds"] = builds;
    Lists::open_from(config, KEY, &list.to_string()).expect("the test's list")
}

fn test_card() -> Card {
    Card {
        name: "A graphics card".to_owned(),
        maker: Maker::Amd,
        kind: CardKind::Own,
        video_memory: 16 << 30,
        driver: Driver {
            id: DriverId::Other,
            name: "a driver".to_owned(),
            version: "1".to_owned(),
            number: [1, 0, 0],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: None,
    }
}

fn test_report() -> Report {
    Report {
        cards: Vec::new(),
        card: Some(test_card()),
        wayland: None,
        memory: None,
        threads: None,
        display: None,
        system: SystemFacts::default(),
        problems: Vec::new(),
    }
}

fn open_worker(root: &Path, lists: Lists, portal: Portal) -> (Worker, mpsc::Receiver<Message>) {
    let folders = Folders {
        config: root.join("config"),
        data: root.join("data"),
    };
    // The game the start runs, which a change of the mods judges the data folder against.
    let game = root.join("game");
    fs::create_dir_all(&game).expect("the game's folder");
    fs::write(game.join("game.exe"), b"MZ").expect("the game's program");
    fs::write(game.join(find::CONFIG_FILE), b"<Game/>").expect("the game's config");
    let mut settings = Settings::load(&folders.config).settings;
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    settings.save(&folders.config).expect("the game's paths");
    let updates = Arc::new(
        Updates::start(lists, &folders.config, None, false, |_| {}).expect("the update thread"),
    );
    let parts = Parts {
        folders: Ok(folders),
        home: Some(root.to_owned()),
        portal,
        exe_from_folder: find::exe_from_folder,
        folder_from_exe: find::folder_from_exe,
        look: Arc::new(|_, _| None),
        check: Arc::new(|_: &Needs| test_report()),
        log: Arc::new(|_: &str| {}),
        prepare: |_, _, _, _| Err(SetupError::Cancelled),
        start: |_| Err(launch::StartError::AlreadyRunning),
        raise_shader_heap: no_heap,
        updates: Some(updates),
        update_events: None,
        clock: test_day,
        download_folder: None,
        person: test_person(),
        look_up: Arc::new(|_, _| Err(LookupError::Cancelled)),
        install_build: Arc::new(|_, _, _, _, _| Err(InstallError::Cancelled)),
        ask_site: Arc::new(|| Some(200)),
        open_browser: Arc::new(|_| Ok(())),
    };
    let (tx, rx) = mpsc::channel();
    let mut worker = Worker::new(parts, Box::new(|_| {}), tx);
    worker.open_state();
    worker.event(Event::OpenMods);
    worker.show();
    (worker, rx)
}

/// The parts of a window that closed on `root`, whose settings name a game there.
pub(super) fn parts_with_a_game(root: &Path) -> Parts {
    let list = list_of(&root.join("config"), &[], &[]);
    let portal = Portal::with_folder_opener(no_choice, no_open);
    let (mut worker, _rx) = open_worker(root, list, portal);
    worker.quit();
    worker.parts
}

/// Hands the worker the messages of its threads until its change is done.
fn finish(worker: &mut Worker, rx: &mpsc::Receiver<Message>) {
    while worker.changing_mod() {
        match rx.recv_timeout(Duration::from_secs(30)).expect("a message") {
            Message::Mod(reply) => worker.mod_reply(reply),
            Message::Job(number, told) => worker.told(number, told),
            Message::ChangesChecked(number, key, opened) => {
                worker.changes_checked(number, &key, opened);
            }
            _ => {}
        }
    }
    worker.show();
}

/// Turns the mod of card `index` on or off and lets the change end.
fn toggle(worker: &mut Worker, rx: &mpsc::Receiver<Message>, index: usize, on: bool) {
    let key = worker.screen.mods.cards[index].key.clone();
    worker.event(Event::Mod(ModAction::Enable(key, on)));
    finish(worker, rx);
}

/// The installed file `name` of the store, in whichever package holds it.
fn installed_file(store: &Path, name: &str) -> PathBuf {
    fs::read_dir(store)
        .expect("the store folder")
        .filter_map(Result::ok)
        .map(|entry| entry.path().join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("no {name} in {}", store.display()))
}

/// A game that ended by itself, as the job tells the worker.
fn ended(root: &Path) -> Told {
    Told::Ended(
        launch::Outcome {
            ending: Ending {
                verdict: Verdict::Ended,
                last_lines: Vec::new(),
            },
            ran: None,
            log: root.join("data").join("logs").join("run.log"),
            larp_log: None,
        },
        Ok(None),
    )
}

/// The first INSTALL on Windows asks once: CANCEL changes nothing and asks again, INSTALL keeps
/// the yes in the settings and goes on with that mod, no other mod asks, and neither does one
/// after a restart. A mod of the person's own asks its own question and does not count.
#[test]
fn the_first_install_asks_once_and_the_yes_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = root.join("config");
    let data = root.join("data");
    let list = list_of(
        &config,
        &[
            mod_entry("light", "Lamp", b"listed", &[]),
            mod_entry("dawn", "Dawn", b"listed", &[]),
        ],
        &[],
    );
    let portal = || Portal::with_folder_opener(no_choice, no_open);
    let (mut worker, rx) = open_worker(&root, list, portal());
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);

    // A mod of the person's own: its own question, and the Windows yes does not count.
    let own = root.join("own.asi");
    fs::write(&own, b"own").unwrap();
    worker.event(Event::Mod(ModAction::ChooseFile(1)));
    worker.chosen(worker.choices, Ok(Some(own.clone())));
    worker.mod_reply(Reply::Inspected(
        1,
        mods::inspect(&own).map_err(|error| error.to_string()),
    ));
    worker.show();
    assert!(worker.screen.mods.warning.is_some());
    assert_eq!(worker.screen.mods.consent, None);
    worker.event(Event::Mod(ModAction::Confirm(1)));
    finish(&mut worker, &rx);
    assert!(
        !worker.more.mods_agreed,
        "adding an own mod counted as a yes"
    );

    // The first INSTALL asks, and nothing is downloaded or written before the answer.
    let before = Store::read(&data).unwrap();
    let first = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(first.clone())));
    worker.show();
    assert_eq!(worker.screen.mods.consent.as_deref(), Some(first.as_str()));
    assert!(!worker.changing_mod());
    assert_eq!(
        Store::read(&data).unwrap(),
        before,
        "an install began before the answer"
    );

    // CANCEL changes nothing, and the next INSTALL asks again.
    worker.event(Event::Mod(ModAction::ConfirmInstall(false)));
    worker.show();
    assert_eq!(worker.screen.mods.consent, None);
    assert!(!worker.changing_mod());
    assert!(!worker.more.mods_agreed);
    assert_eq!(
        Store::read(&data).unwrap(),
        before,
        "CANCEL changed the store"
    );
    worker.event(Event::Mod(ModAction::Install(first.clone())));
    worker.show();
    assert_eq!(worker.screen.mods.consent.as_deref(), Some(first.as_str()));

    // INSTALL keeps the yes in the settings file at once and installs that mod.
    worker.event(Event::Mod(ModAction::ConfirmInstall(true)));
    assert!(worker.more.mods_agreed);
    assert!(
        Settings::load(&config).settings.mods_agreed,
        "the yes was not saved"
    );
    assert!(worker.changing_mod());
    finish(&mut worker, &rx);
    let card = &worker.screen.mods.cards[0];
    assert_eq!((card.enabled, card.problem.as_ref()), (Some(true), None));
    assert_eq!(Store::read(&data).unwrap().installed().len(), 2);

    // No other mod asks.
    let second = worker.screen.mods.cards[1].key.clone();
    worker.event(Event::Mod(ModAction::Install(second)));
    worker.show();
    assert_eq!(worker.screen.mods.consent, None);
    assert!(worker.changing_mod());
    finish(&mut worker, &rx);
    assert_eq!(Store::read(&data).unwrap().installed().len(), 3);

    // After a restart it asks no more either.
    worker.quit();
    drop(worker);
    let list = list_of(&config, &[mod_entry("third", "Third", b"third", &[])], &[]);
    let (mut restarted, rx) = open_worker(&root, list, portal());
    assert!(restarted.more.mods_agreed);
    let server = Server::of(b"third");
    restarted.library.server = Some(server.door);
    let third = restarted.screen.mods.cards[0].key.clone();
    restarted.event(Event::Mod(ModAction::Install(third)));
    restarted.show();
    assert_eq!(restarted.screen.mods.consent, None);
    assert!(restarted.changing_mod());
    finish(&mut restarted, &rx);
    assert_eq!(Store::read(&data).unwrap().installed().len(), 4);
    restarted.quit();
}

/// A mod the list calls malware goes off by itself once that list is taken, says why, and its
/// switch cannot be turned on again.
#[test]
fn a_mod_the_list_blocks_goes_off_and_stays_off() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = root.join("config");
    let list = list_of(&config, &[mod_entry("light", "Lamp", b"listed", &[])], &[]);
    let (mut worker, rx) = open_worker(&root, list, Portal::with_folder_opener(no_choice, no_open));
    worker.more.mods_agreed = true;
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(key)));
    finish(&mut worker, &rx);
    assert_eq!(worker.screen.mods.cards[0].enabled, Some(true));

    let mut list: Value = serde_json::from_str(LIST).expect("the built-in list");
    list["dropped"] = json!([{
        "kind": "mod", "id": "light", "reason": "malware", "text": "It reads your files.",
    }]);
    let lists = Lists::open_from(&config, KEY, &list.to_string()).expect("the test's list");
    let updates = Updates::start(lists, &config, None, false, |_| {}).expect("the update thread");
    worker.updates = Some(Arc::new(updates));
    worker.show();
    finish(&mut worker, &rx);
    toggle(&mut worker, &rx, 0, true);
    let card = &worker.screen.mods.cards[0];
    assert_eq!(card.enabled, Some(false));
    assert_eq!(card.problem, Some(words::blocked("It reads your files.")));
    let store = Store::read(&root.join("data")).unwrap();
    assert!(!store.installed()[0].enabled());
    worker.quit();
}

/// An older settings file without the yes reads as not asked yet, and the first INSTALL asks.
#[test]
fn an_older_settings_file_without_the_yes_asks_before_the_first_install() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = root.join("config");
    fs::create_dir_all(&config).unwrap();
    let mut older = serde_json::to_value(Settings::default()).unwrap();
    older.as_object_mut().unwrap().remove("mods_agreed");
    fs::write(config.join("settings.json"), older.to_string()).unwrap();
    let list = list_of(&config, &[mod_entry("light", "Lamp", b"listed", &[])], &[]);
    let (mut worker, _rx) =
        open_worker(&root, list, Portal::with_folder_opener(no_choice, no_open));
    assert!(
        !worker.more.mods_agreed,
        "an older file reads as not asked yet"
    );
    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(key.clone())));
    worker.show();
    assert_eq!(worker.screen.mods.consent.as_deref(), Some(key.as_str()));
    assert!(!worker.changing_mod());
    worker.quit();
}

/// Another program holds the settings file at the start, so that it can be neither read nor moved
/// aside: the size of the closed window alone does not write the defaults over it.
#[test]
fn the_closed_windows_size_leaves_a_settings_file_that_was_held() {
    use std::os::windows::fs::OpenOptionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = root.join("config");
    let list = list_of(&config, &[], &[]);
    let (mut worker, _rx) =
        open_worker(&root, list, Portal::with_folder_opener(no_choice, no_open));
    // Lets go of the settings, to open them anew while another program holds the file.
    worker.state = None;
    let file = config.join("settings.json");
    let before = fs::read(&file).unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    worker.open_state();
    drop(held);
    worker.keep_window_size([1040, 720]);
    assert_eq!(fs::read(&file).unwrap(), before);
    worker.quit();
}

/// MW-13: a recorded mod file deleted from its package and a helper's file deleted from its
/// package each carry the antivirus line on Windows, in the window and in the engine's own text
/// that `--play` prints.
#[test]
fn a_missing_mod_file_and_a_missing_helper_carry_the_antivirus_line() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = root.join("config");
    let data = root.join("data");
    let list = list_of(
        &config,
        &[mod_entry("lamp", "Lamp", b"listed", &["hook"])],
        &[helper_entry("hook", "Shared hook", b"listed")],
    );
    let (mut worker, rx) = open_worker(&root, list, Portal::with_folder_opener(no_choice, no_open));
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(key)));
    worker.event(Event::Mod(ModAction::ConfirmInstall(true)));
    assert!(worker.changing_mod());
    finish(&mut worker, &rx);
    let card = &worker.screen.mods.cards[0];
    assert_eq!((card.enabled, card.problem.as_ref()), (Some(true), None));
    let store = data.join("tools").join(".mods-windows");

    // A recorded `.asi` gone from its package.
    let beam = installed_file(&store, "beam.asi");
    fs::remove_file(&beam).unwrap();
    toggle(&mut worker, &rx, 0, false);
    toggle(&mut worker, &rx, 0, true);
    assert_eq!(
        worker.screen.mods.cards[0].problem.as_deref(),
        Some(
            "Lamp is missing its file beam.asi. Turn it off, or remove it and add it again. Your \
             antivirus may have removed it."
        )
    );

    // The helper's file gone from its package.
    fs::write(&beam, b"listed").unwrap();
    toggle(&mut worker, &rx, 0, false);
    toggle(&mut worker, &rx, 0, true);
    assert_eq!(
        (
            worker.screen.mods.cards[0].enabled,
            worker.screen.mods.cards[0].problem.as_ref()
        ),
        (Some(true), None)
    );
    let hook = installed_file(&store, "hook.dll");
    fs::remove_file(&hook).unwrap();
    toggle(&mut worker, &rx, 0, false);
    toggle(&mut worker, &rx, 0, true);
    assert_eq!(
        worker.screen.mods.cards[0].problem.as_deref(),
        Some(
            "Shared hook was changed or removed. Remove a mod that needs it, then install that \
             mod again. Your antivirus may have removed it."
        )
    );

    // The engine's own text, which `--play` prints, carries the line too.
    let missing = Error::Missing {
        name: "Lamp".to_owned(),
        file: "beam.asi".to_owned(),
    };
    assert!(
        missing
            .to_string()
            .ends_with("Your antivirus may have removed it.")
    );
    let helper = Error::Helper {
        name: "Shared hook".to_owned(),
    };
    assert!(
        helper
            .to_string()
            .ends_with("Your antivirus may have removed it.")
    );
    worker.quit();
}

/// Waits for the stand-in opener to be given `folder`.
fn wait_opened(folder: &Path) -> PathBuf {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let found = OPENED
            .lock()
            .expect("the opened folders")
            .iter()
            .find(|path| path.as_path() == folder)
            .cloned();
        if let Some(found) = found {
            return found;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("{} was not opened", folder.display());
}

/// MW-15: the other folder is read when the Mods page opens and after a game, and the line's
/// button opens that folder. A folder gone from disk gives no line, and the button opens nothing.
#[test]
fn the_other_folder_is_read_after_a_game_and_its_button_opens_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let base = root.join("localappdata");
    let folder = base.join("larp").join("mods");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("one.dll"), b"code").unwrap();
    let list = list_of(&root.join("config"), &[], &[]);
    let portal = Portal::with_folder_opener(no_choice, record_open);
    let (mut worker, _rx) = open_worker(&root, list, portal);
    worker.library.other_door = Some(base);
    worker.event(Event::OpenMods);
    worker.show();
    assert_eq!(worker.screen.mods.other_mods, Some(1));

    // After a game the folder is read again.
    fs::write(folder.join("two.asi"), b"code").unwrap();
    worker.told(1, ended(&root));
    worker.show();
    assert_eq!(worker.screen.mods.other_mods, Some(2));

    // The line's button opens that folder.
    OPENED.lock().expect("the opened folders").clear();
    worker.event(Event::Mod(ModAction::OpenOtherFolder));
    assert_eq!(wait_opened(&folder), folder);

    // Without the folder there is no line, and the button opens nothing.
    fs::remove_dir_all(&folder).unwrap();
    worker.event(Event::OpenMods);
    worker.show();
    assert_eq!(worker.screen.mods.other_mods, None);
    OPENED.lock().expect("the opened folders").clear();
    worker.event(Event::Mod(ModAction::OpenOtherFolder));
    thread::sleep(Duration::from_millis(100));
    assert!(OPENED.lock().expect("the opened folders").is_empty());
    worker.quit();
}

/// `path` without the `\\?\` prefix `fs::canonicalize` adds on Windows.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path.to_owned(),
    }
}

/// Units of UTF-16 in `path`.
fn units(path: &Path) -> usize {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().count()
}

/// A folder below `base` whose path is `len` UTF-16 units long.
fn folder_of_len(base: &Path, len: usize) -> PathBuf {
    let mut folder = base.to_owned();
    let mut need = len - units(&folder);
    assert!(need >= 2, "the base path is too long");
    while need > 0 {
        let mut take = (need - 1).min(60);
        if need - (take + 1) == 1 {
            take -= 1;
        }
        assert!(take > 0, "cannot make a path of {len} units");
        folder.push("d".repeat(take));
        need -= take + 1;
    }
    fs::create_dir_all(&folder).expect("make the folder");
    folder
}

/// The units of the path the game opens for `file` in the start folder of `worker`'s larp or
/// build chosen now, in `data`.
fn game_units(worker: &Worker, data: &Path, file: &str) -> usize {
    let updates = worker.updates.as_ref().expect("the updates");
    let files = worker
        .start_files(updates, &worker.more, data)
        .expect("the start's files");
    let start = crate::engine::setup::start_folder(data, &files).expect("the start folder");
    let executable = match &files.build {
        Some(build) => build.executable.clone(),
        None => PathBuf::from("bin").join("larp.exe"),
    };
    let parent = executable.parent().unwrap_or_else(|| Path::new(""));
    units(&start.join(parent).join("mods").join(file))
}

fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        archive
            .start_file(*name, SimpleFileOptions::default())
            .expect("start a file");
        archive.write_all(bytes).expect("pack a file");
    }
    archive.finish().expect("end the archive").into_inner()
}

fn release_of(
    build: &crate::engine::list::Build,
    version: &str,
    published: u64,
    server: &Server,
    archive: &[u8],
) -> Release {
    Release {
        version: version.to_owned(),
        published,
        fraction: String::new(),
        asset: "fast.zip".to_owned(),
        size: archive.len() as u64,
        source: Source::of(build).key(),
        download: Download::Single(server.address("fast.zip")),
        sums: None,
        archive: Archive::Zip,
    }
}

fn build_json(
    id: &str,
    name: &str,
    repository: &str,
    executable: &str,
    systems: &[&str],
    makers: &[&str],
) -> Value {
    json!({
        "id": id, "name": name, "line": "A build of the test's own.",
        "repository": repository, "executable": executable,
        "systems": systems, "makers": makers,
    })
}

/// MW-9 through the window: a path past 259 units at the game in the start folder of the larp
/// chosen now refuses a listed mod before any download and an added one before any copy; a
/// helper's file is counted too, and 259 units pass.
#[test]
fn a_mod_path_over_259_units_is_refused_before_download_and_copy() {
    let dir = tempfile::tempdir().unwrap();
    let base = plain(&dir.path().canonicalize().unwrap());
    let lamp = [mod_entry("lamp", "Lamp", b"listed", &[])];

    // The official larp's start folder is measured once below a data folder of a known length.
    let probe_root = folder_of_len(&base, 120);
    let (mut probe, _rx) = open_worker(
        &probe_root,
        list_of(&probe_root.join("config"), &lamp, &[]),
        Portal::with_folder_opener(no_choice, no_open),
    );
    probe.known_card = Some(test_card());
    let probe_data = probe
        .state
        .as_ref()
        .expect("the state")
        .data_folder()
        .to_owned();
    let probe_len = game_units(&probe, &probe_data, "beam.asi");
    let probe_units = units(&probe_data);
    probe.quit();
    drop(probe);
    let data_len = |target: usize| -> usize { probe_units + target - probe_len };

    // A listed mod whose file would come to 260 units is refused before any download.
    let long = data_len(260);
    let root = folder_of_len(&base, long - 5);
    let (mut worker, _rx) = open_worker(
        &root,
        list_of(&root.join("config"), &lamp, &[]),
        Portal::with_folder_opener(no_choice, no_open),
    );
    worker.known_card = Some(test_card());
    let data = worker
        .state
        .as_ref()
        .expect("the state")
        .data_folder()
        .to_owned();
    assert_eq!(units(&data), long, "the long data folder");
    assert_eq!(game_units(&worker, &data, "beam.asi"), 260);
    worker.more.mods_agreed = true;
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(key)));
    worker.show();
    assert!(!worker.changing_mod(), "the install began");
    assert_eq!(
        worker.screen.mods.cards[0].problem.as_deref(),
        Some(
            "The path of your data folder is too long for the mod \"Lamp\". Move the data folder \
             to a shorter path."
        )
    );
    assert_eq!(Store::read(&data).unwrap(), Store::default());
    assert!(!data.join("tools").exists(), "something was downloaded");

    // An added mod whose file would come to 260 units is refused before any copy.
    let own = base.join("own").join("beam.asi");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::write(&own, b"own").unwrap();
    worker.event(Event::Mod(ModAction::ChooseFile(1)));
    worker.chosen(worker.choices, Ok(Some(own.clone())));
    worker.mod_reply(Reply::Inspected(
        1,
        mods::inspect(&own).map_err(|error| error.to_string()),
    ));
    worker.show();
    assert!(worker.screen.mods.warning.is_some());
    worker.event(Event::Mod(ModAction::Confirm(1)));
    worker.show();
    assert!(!worker.changing_mod(), "the copy began");
    assert_eq!(
        worker.screen.mods.problem.as_deref(),
        Some(
            "The path of your data folder is too long for the mod \"beam.asi\". Move the data \
             folder to a shorter path."
        )
    );
    assert_eq!(Store::read(&data).unwrap(), Store::default());
    assert!(!data.join("tools").exists(), "something was copied");
    worker.quit();
    drop(worker);

    // At 259 units a listed mod is installed.
    let short = data_len(259);
    let root = folder_of_len(&base, short - 5);
    let short_mods = [mod_entry("short", "Short", b"listed", &[])];
    let (mut worker, rx) = open_worker(
        &root,
        list_of(&root.join("config"), &short_mods, &[]),
        Portal::with_folder_opener(no_choice, no_open),
    );
    worker.known_card = Some(test_card());
    let data = worker
        .state
        .as_ref()
        .expect("the state")
        .data_folder()
        .to_owned();
    assert_eq!(game_units(&worker, &data, "beam.asi"), 259);
    worker.more.mods_agreed = true;
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(key)));
    assert!(worker.changing_mod());
    finish(&mut worker, &rx);
    let card = &worker.screen.mods.cards[0];
    assert_eq!((card.enabled, card.problem.as_ref()), (Some(true), None));
    assert_eq!(Store::read(&data).unwrap().installed().len(), 1);
    worker.quit();
    drop(worker);

    // A helper's file is counted too: the mod's own file fits, the helper's does not.
    let helper_file = "a-long-helper-file-name.dll";
    let lamp = [mod_entry("lamp", "Lamp", b"listed", &["hook"])];
    let hook = [json!({
        "id": "hook", "name": "Shared hook", "licence": "MIT", "credits": "Hook kit",
        "files": [{"kind": "plain", "size": b"listed".len(), "sha256": hash(b"listed"),
            "addresses": ["https://mods.example/hook"], "installed": [helper_file]}]
    })];
    let (mut worker, _rx) = open_worker(
        &root,
        list_of(&root.join("config"), &lamp, &hook),
        Portal::with_folder_opener(no_choice, no_open),
    );
    worker.known_card = Some(test_card());
    worker.more.mods_agreed = true;
    let before = Store::read(&data).unwrap();
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(key)));
    worker.show();
    assert!(
        !worker.changing_mod(),
        "the install with the long helper began"
    );
    assert_eq!(
        worker.screen.mods.cards[0].problem.as_deref(),
        Some(
            "The path of your data folder is too long for the mod \"Lamp\". Move the data folder \
             to a shorter path."
        )
    );
    assert_eq!(Store::read(&data).unwrap(), before);
    worker.quit();
}

/// MW-9: the window judges the path against the build chosen now: a data folder whose official
/// larp's start folder would put a file at 260 units installs under a chosen build whose start
/// folder is shorter, and refuses with no build chosen.
#[test]
fn the_window_judges_the_long_path_against_the_build_chosen_now() {
    let dir = tempfile::tempdir().unwrap();
    let base = plain(&dir.path().canonicalize().unwrap());
    let lamp = [mod_entry("lamp", "Lamp", b"listed", &[])];
    let probe_root = folder_of_len(&base, 120);
    let (mut probe, _rx) = open_worker(
        &probe_root,
        list_of(&probe_root.join("config"), &lamp, &[]),
        Portal::with_folder_opener(no_choice, no_open),
    );
    probe.known_card = Some(test_card());
    let probe_data = probe
        .state
        .as_ref()
        .expect("the state")
        .data_folder()
        .to_owned();
    let probe_len = game_units(&probe, &probe_data, "beam.asi");
    let probe_units = units(&probe_data);
    probe.quit();
    drop(probe);
    let long = probe_units + 260 - probe_len;
    let root = folder_of_len(&base, long - 5);
    let builds_json = json!([build_json(
        "fast",
        "Fast",
        "https://forge.example/maker/fast",
        "run.exe",
        &["windows"],
        &[]
    )]);
    let (mut worker, rx) = open_worker(
        &root,
        list_of_builds(&root.join("config"), &lamp, builds_json),
        Portal::with_folder_opener(no_choice, no_open),
    );
    worker.known_card = Some(test_card());
    worker.report = Some(test_report());
    let data = worker
        .state
        .as_ref()
        .expect("the state")
        .data_folder()
        .to_owned();
    assert_eq!(game_units(&worker, &data, "beam.asi"), 260);

    // The chosen build is installed into the data folder.
    let build = worker
        .updates
        .as_ref()
        .expect("the updates")
        .with_lists(|lists| {
            lists
                .current()
                .builds
                .iter()
                .find(|build| build.id == "fast")
                .cloned()
        })
        .expect("the listed build");
    let archive = zip_bytes(&[("run.exe", b"run")]);
    let server = Server::of(&archive);
    let release = release_of(&build, "v1", 1, &server, &archive);
    let judged = worker
        .state
        .as_mut()
        .expect("the state")
        .judge()
        .expect("judge the data folder");
    builds::install_with(
        &Conduct::through(server.door),
        judged.path(),
        &build,
        &release,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install the build");
    drop(judged);
    worker.more.mods_agreed = true;
    worker.more.build = Some("fast".to_owned());
    worker
        .more
        .warned_sources
        .insert("fast".to_owned(), Source::of(&build));
    let chosen = game_units(&worker, &data, "beam.asi");
    assert!(chosen <= 259, "{chosen}");

    // With no build chosen the official larp's longer start folder refuses; with the chosen build
    // the mod installs.
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let key = worker.screen.mods.cards[0].key.clone();
    worker.more.build = None;
    worker.event(Event::Mod(ModAction::Install(key.clone())));
    worker.show();
    assert!(!worker.changing_mod());
    assert_eq!(
        worker.screen.mods.cards[0].problem.as_deref(),
        Some(
            "The path of your data folder is too long for the mod \"Lamp\". Move the data folder \
             to a shorter path."
        )
    );
    worker.more.build = Some("fast".to_owned());
    worker.event(Event::Mod(ModAction::Install(key)));
    assert!(
        worker.changing_mod(),
        "the install under the chosen build did not begin"
    );
    finish(&mut worker, &rx);
    let card = &worker.screen.mods.cards[0];
    assert_eq!((card.enabled, card.problem.as_ref()), (Some(true), None));
    worker.quit();
}

/// The saves and a mod change wait for each other on Windows too: a look at the saves does not
/// start under a mod change, and a mod change waits while the saves are read or written.
#[test]
fn the_saves_and_a_mod_change_wait_for_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let list = list_of(
        &root.join("config"),
        &[mod_entry("light", "Lamp", b"listed", &[])],
        &[],
    );
    let (mut worker, rx) = open_worker(&root, list, Portal::with_folder_opener(no_choice, no_open));
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    worker.more.mods_agreed = true;
    // As after a first game.
    fs::create_dir_all(root.join("data/save-store")).unwrap();
    worker.refresh_saves();
    worker.show();
    assert!(!worker.screen.saves.reading);
    assert_eq!(worker.screen.mods.status, None);

    // A mod change holds the saves busy: no look at them starts under it.
    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(key)));
    worker.show();
    assert!(worker.changing_mod());
    for event in [Event::OpenSaves, Event::Back, Event::OpenSaves] {
        worker.event(event);
        worker.show();
        assert_eq!(worker.screen.saves.state, SaveState::Busy);
        assert!(!worker.screen.saves.reading);
    }
    finish(&mut worker, &rx);
    assert!(worker.screen.saves.reading);

    // The saves hold a mod change back until their look ends.
    worker.event(Event::OpenMods);
    worker.show();
    let card = worker.screen.mods.cards[0].clone();
    assert_eq!((card.enabled, card.problem), (Some(true), None));
    assert_eq!(
        worker.screen.mods.status.as_deref(),
        Some("Checking your saves.")
    );
    worker.event(Event::Mod(ModAction::Enable(card.key.clone(), false)));
    assert!(
        !worker.changing_mod(),
        "a mod changed while the saves were read"
    );
    loop {
        if let Message::Saves(number, answer) = rx.recv_timeout(Duration::from_secs(30)).unwrap() {
            worker.saves_answered(number, *answer);
            break;
        }
    }
    worker.show();
    assert_eq!(worker.screen.saves.state, SaveState::Ready);
    assert_eq!(worker.screen.mods.status, None);
    worker.saves.writing = true;
    worker.show();
    assert_eq!(
        worker.screen.mods.status.as_deref(),
        Some("A game or save operation is still running.")
    );
    worker.saves.writing = false;
    worker.show();
    worker.event(Event::Mod(ModAction::Enable(card.key, false)));
    assert!(worker.changing_mod());
    finish(&mut worker, &rx);
    assert_eq!(worker.screen.mods.cards[0].enabled, Some(false));
    worker.quit();
}

/// A mod change holds back a clear, a build's change and Play on Windows too, and lets them
/// through once it ends; the change fails before taking the game's lock, so the window's own
/// guards are what the test sees.
#[test]
fn a_mod_change_holds_back_storage_builds_and_play() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let list = list_of(
        &root.join("config"),
        &[mod_entry("light", "Lamp", b"listed", &[])],
        &[],
    );
    let (mut worker, rx) = open_worker(&root, list, Portal::with_folder_opener(no_choice, no_open));
    worker.known_card = Some(test_card());
    worker.report = Some(test_report());
    worker.more.mods_agreed = true;
    // A `tools` entry that is no folder makes the change fail before it takes the game's lock.
    fs::write(root.join("data").join("tools"), b"not a folder").unwrap();
    worker.show();
    // With no mod change nothing holds the other work back.
    assert_eq!(worker.storage_blocked(), None);
    assert_eq!(worker.builds_unavailable(), None);
    assert_eq!(worker.screen.stage, Stage::Ready);

    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(key)));
    assert!(worker.changing_mod());
    worker.show();
    assert_eq!(
        worker.storage_blocked().as_deref(),
        Some(words::STORAGE_BUSY)
    );
    assert_eq!(
        worker.builds_unavailable().as_deref(),
        Some("Wait for the mod change to finish.")
    );
    assert_eq!(
        worker.screen.stage,
        Stage::Blocked("Wait for the mod change to finish.".to_owned())
    );

    // Once the change ends, each is let through again.
    finish(&mut worker, &rx);
    worker.show();
    assert_eq!(worker.storage_blocked(), None);
    assert_eq!(worker.builds_unavailable(), None);
    worker.quit();
}

/// While a mod change holds the game's lock, Relaunch waits for it, not for a game, and the
/// clear and the builds wait for it too; once it ends, Relaunch and the rest are free again.
#[test]
fn a_mod_change_holds_relaunch_clear_and_builds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let list = list_of(
        &root.join("config"),
        &[mod_entry("light", "Lamp", b"listed", &[])],
        &[],
    );
    let (mut worker, rx) = open_worker(&root, list, Portal::with_folder_opener(no_choice, no_open));
    worker.known_card = Some(test_card());
    worker.report = Some(test_report());
    worker.more.mods_agreed = true;
    let (door, done, held) = stalled_host();
    worker.library.server = Some(door);
    worker.show();
    assert_eq!(worker.relaunch_waits(), None);

    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(key)));
    assert!(worker.changing_mod());
    let data = worker
        .state
        .as_ref()
        .expect("the state")
        .data_folder()
        .to_owned();
    let deadline = Instant::now() + Duration::from_secs(30);
    while launch::holder(&data).expect("the locks") != Some(launch::Holder::Game) {
        assert!(
            Instant::now() < deadline,
            "the mod change never took the lock"
        );
        thread::sleep(Duration::from_millis(10));
    }
    worker.launcher_replaced(Ok(Replaced {
        version: "0.2.0".to_owned(),
        path: root.join("sixstar.cmd"),
    }));
    worker.look_outside();
    worker.show();
    assert_eq!(worker.relaunch_waits(), Some(RelaunchWait::ModWork));
    assert_eq!(
        worker.storage_blocked().as_deref(),
        Some(words::STORAGE_WHILE_PLAYING)
    );
    assert_eq!(
        worker.builds_unavailable().as_deref(),
        Some("Wait for the mod change to finish.")
    );

    drop(done);
    held.join().expect("the stalled host");
    finish(&mut worker, &rx);
    worker.look_outside();
    worker.show();
    assert_eq!(worker.relaunch_waits(), None);
    assert_eq!(worker.storage_blocked(), None);
    assert_eq!(worker.builds_unavailable(), None);
    assert_eq!(worker.screen.stage, Stage::Ready);
    worker.quit();
}

/// A stand-in host whose first connection is held until the test lets it go.
fn stalled_host() -> (
    std::net::SocketAddr,
    mpsc::Sender<()>,
    thread::JoinHandle<()>,
) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
    listener
        .set_nonblocking(true)
        .expect("a listener that does not wait");
    let door = listener.local_addr().expect("the listener's address");
    let (done, waiting) = mpsc::channel::<()>();
    let held = thread::spawn(move || {
        let start = Instant::now();
        loop {
            match listener.accept() {
                Ok((_stream, _)) => {
                    let _ = waiting.recv_timeout(Duration::from_secs(30));
                    return;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if start.elapsed() > Duration::from_secs(30) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return,
            }
        }
    });
    (door, done, held)
}
