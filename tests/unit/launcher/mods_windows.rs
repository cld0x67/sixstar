//! MW-13 to MW-15 on Windows: the first INSTALL asks once and the yes is remembered in the
//! settings, a mod refused for a missing file or helper carries the antivirus line, and the Mods
//! page reads larp's own mods folder when it opens, after a game and when its button is pressed.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::digest;
use serde_json::{Value, json};

use super::mods::Reply;
use super::{
    Choice, Event, Message, Parts, Portal, PortalError, Told, Worker, test_day, test_person,
};
use crate::engine::builds::{InstallError, LookupError};
use crate::engine::find;
use crate::engine::hardware::{HeapError, Needs, Raised, Report, SystemFacts};
use crate::engine::launch;
use crate::engine::list::Lists;
use crate::engine::mods::{self, Error, Store};
use crate::engine::setup::SetupError;
use crate::engine::state::{Folders, Settings};
use crate::engine::test_server::Server;
use crate::engine::update::Updates;
use crate::engine::watch::{Ending, Verdict};
use crate::ui::screen::ModAction;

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
        check: Arc::new(|_: &Needs| Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        }),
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
