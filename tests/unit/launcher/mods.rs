//! Deliver chooser and inspection replies at precise points in the worker's event stream.

use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use aws_lc_rs::digest;
use serde_json::{Value, json};

use super::mods::Reply;
use super::tests::{home_folders, parts_on};
use super::{After, Event, Message, PortalError, Worker};
use crate::engine::hardware::{Report, SystemFacts};
use crate::engine::list::{Accepted, Lists};
use crate::engine::mods::{self, Error, Store};
use crate::engine::setup::SetupError;
use crate::engine::setup::tests::Key;
use crate::engine::test_server::Server;
use crate::engine::update::Updates;
use crate::ui::SaveState;
use crate::ui::Stage;
use crate::ui::screen::ModAction;

const LIST: &str = include_str!("../../../src/engine/list/built-in.json");

fn worker(root: &Path, lists: Lists) -> (Worker, mpsc::Receiver<Message>) {
    let (folders, _) = home_folders(root);
    let updates = Arc::new(Updates::start(lists, &folders.config, None, false, |_| {}).unwrap());
    let parts = parts_on(root, folders, updates);
    let (tx, rx) = mpsc::channel();
    let mut worker = Worker::new(parts, Box::new(|_| {}), tx);
    worker.open_state();
    worker.event(Event::OpenMods);
    worker.show();
    (worker, rx)
}

fn inspected(path: &Path) -> Result<mods::Selection, String> {
    mods::inspect(path).map_err(|error| error.to_string())
}

/// Hands the worker the next answer of its threads. The look at larp's files is one of them,
/// because Play waits for it.
fn take_next(worker: &mut Worker, rx: &mpsc::Receiver<Message>) {
    match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
        Message::Mod(reply) => worker.mod_reply(reply),
        Message::Job(number, told) => worker.told(number, told),
        Message::ChangesChecked(number, key, opened) => {
            worker.changes_checked(number, &key, opened);
        }
        _ => {}
    }
}

fn finish(worker: &mut Worker, rx: &mpsc::Receiver<Message>) {
    while worker.changing_mod() {
        take_next(worker, rx);
    }
    worker.show();
}

/// Adds the file at `path`, as a person does who chooses it and answers the warning.
fn add(worker: &mut Worker, rx: &mpsc::Receiver<Message>, number: i32, path: &Path) {
    worker.event(Event::Mod(ModAction::ChooseFile(number)));
    worker.chosen(worker.choices, Ok(Some(path.to_owned())));
    worker.mod_reply(Reply::Inspected(number, inspected(path)));
    worker.event(Event::Mod(ModAction::Confirm(number)));
    assert!(worker.changing_mod(), "{}", path.display());
    finish(worker, rx);
}

/// Adds the folder at `path`, as a person does who chooses it and answers the warning.
fn add_folder(worker: &mut Worker, rx: &mpsc::Receiver<Message>, number: i32, path: &Path) {
    worker.event(Event::Mod(ModAction::ChooseFolder(number)));
    worker.chosen(worker.choices, Ok(Some(path.to_owned())));
    worker.mod_reply(Reply::Inspected(number, inspected(path)));
    worker.event(Event::Mod(ModAction::Confirm(number)));
    assert!(worker.changing_mod(), "{}", path.display());
    finish(worker, rx);
}

/// Presses Play and lets the start end, which these tests let fail.
fn play(worker: &mut Worker, rx: &mpsc::Receiver<Message>) -> Stage {
    worker.event(Event::Play);
    while worker.play_kept.is_some() {
        take_next(worker, rx);
        worker.go_on_with_play();
    }
    assert!(worker.job.is_some(), "Play did nothing");
    while worker.job.is_some() {
        take_next(worker, rx);
    }
    worker.show();
    worker.screen.stage.clone()
}

/// Local mods of one name are told apart by a number behind it wherever a person reads the name, and
/// each keeps its own when another goes. In the store every file keeps the name it came with.
#[test]
fn local_mods_of_one_name_are_numbered_in_the_list_and_in_every_sentence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (mut worker, rx) = worker(&root, Lists::open(&root.join("config")));
    for (number, name) in [(1, "lamp.asi"), (2, "LAMP.asi"), (3, "lamp.asi")] {
        let file = root.join(format!("from-{number}")).join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, format!("mod {number}")).unwrap();
        add(&mut worker, &rx, number, &file);
    }
    let names = |worker: &Worker| -> Vec<String> {
        let cards = worker.screen.mods.cards.iter();
        cards.map(|card| card.name.clone()).collect()
    };
    let problem = |worker: &Worker, at: usize| worker.screen.mods.cards[at].problem.clone();
    assert_eq!(names(&worker), ["lamp.asi", "LAMP.asi (2)", "lamp.asi (3)"]);
    assert_eq!(
        problem(&worker, 2).as_deref(),
        Some("lamp.asi already uses lamp.asi.")
    );

    // The second one on in place of the first: the sentence names that one.
    for (at, on) in [(0, false), (1, true)] {
        let key = worker.screen.mods.cards[at].key.clone();
        worker.event(Event::Mod(ModAction::Enable(key, on)));
        finish(&mut worker, &rx);
    }
    assert_eq!(
        problem(&worker, 2).as_deref(),
        Some("LAMP.asi (2) already uses lamp.asi.")
    );

    let first = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Remove(first)));
    finish(&mut worker, &rx);
    assert_eq!(names(&worker), ["LAMP.asi (2)", "lamp.asi (3)"]);
    let store = Store::read(&root.join("data")).unwrap();
    let data = worker.state.as_mut().unwrap().judge().unwrap();
    for (item, file) in store.installed().iter().zip(["LAMP.asi", "lamp.asi"]) {
        assert!(item.folder(&data).join(file).is_file(), "{}", item.name());
    }
}

/// The sentence of a Play that a mod stopped leaves with that mod's fault, whichever way a person
/// mends it, and not with another change. How a game ended is no such sentence.
#[test]
fn a_play_refused_for_a_mod_stops_saying_so_once_that_mod_is_mended() {
    type Mend = fn(&mut Worker, &mpsc::Receiver<Message>, &Path);
    let mends: [(&str, Mend); 4] = [
        ("turned off", |worker, rx, _| {
            let key = worker.screen.mods.cards[0].key.clone();
            worker.event(Event::Mod(ModAction::Enable(key, false)));
            finish(worker, rx);
        }),
        ("removed", |worker, rx, _| {
            let key = worker.screen.mods.cards[0].key.clone();
            worker.event(Event::Mod(ModAction::Remove(key)));
            finish(worker, rx);
        }),
        ("removed and added again", |worker, rx, root| {
            let key = worker.screen.mods.cards[0].key.clone();
            worker.event(Event::Mod(ModAction::Remove(key)));
            finish(worker, rx);
            add(worker, rx, 9, &root.join("lamp.asi"));
        }),
        ("its file put back", |worker, _, root| {
            let store = Store::read(&root.join("data")).unwrap();
            let data = worker.state.as_mut().unwrap().judge().unwrap();
            let file = store.installed()[0].folder(&data).join("lamp.asi");
            fs::copy(root.join("lamp.asi"), file).unwrap();
            worker.event(Event::OpenMods);
            worker.show();
        }),
    ];
    for (what, mend) in mends {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (mut worker, rx) = worker(&root, Lists::open(&root.join("config")));
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        // The setup's own look at the mods, before anything is downloaded.
        worker.parts.prepare = |data, _, _, _, _| {
            mods::active(&mods::Tools::find(data.path())?)?;
            Err(SetupError::Cancelled)
        };
        for (number, name) in [(1, "lamp.asi"), (2, "beam.dll")] {
            fs::write(root.join(name), name).unwrap();
            add(&mut worker, &rx, number, &root.join(name));
        }
        let store = Store::read(&root.join("data")).unwrap();
        let data = worker.state.as_mut().unwrap().judge().unwrap();
        fs::remove_file(store.installed()[0].folder(&data).join("lamp.asi")).unwrap();
        drop(data);

        let refused = play(&mut worker, &rx);
        assert_eq!(
            refused,
            Stage::Failed(
                "lamp.asi is missing its file lamp.asi. Turn it off, or remove it and add it again."
                    .to_owned()
            ),
            "{what}"
        );
        // Another mod is none of it.
        let other = worker.screen.mods.cards[1].key.clone();
        worker.event(Event::Mod(ModAction::Enable(other, false)));
        finish(&mut worker, &rx);
        worker.event(Event::OpenMods);
        worker.show();
        assert_eq!(worker.screen.stage, refused, "{what}: before it");

        mend(&mut worker, &rx, &root);
        assert_eq!(worker.screen.stage, Stage::Ready, "{what}");

        let crashed = Stage::Crashed(vec!["the last line".to_owned()]);
        worker.after = Some(After {
            stage: crashed.clone(),
            failure: None,
            crash: None,
            played: None,
            no_backup: None,
        });
        let other = worker.screen.mods.cards.iter();
        let other = other.filter(|card| card.name == "beam.dll");
        let key = other.map(|card| card.key.clone()).next().unwrap();
        worker.event(Event::Mod(ModAction::Enable(key, true)));
        finish(&mut worker, &rx);
        assert_eq!(worker.screen.stage, crashed, "{what}: a crash stays");
        worker.quit();
    }
}

/// A file of the person's in the start folder stops Play only while a mod is on: the sentence that
/// named it leaves with the last one, and the file stays.
#[test]
fn a_play_refused_for_a_file_beside_the_mods_stops_saying_so_once_they_are_off() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (mut worker, rx) = worker(&root, Lists::open(&root.join("config")));
    worker.report = Some(Report {
        cards: Vec::new(),
        card: None,
        wayland: None,
        memory: None,
        threads: None,
        display: None,
        system: SystemFacts::default(),
        problems: Vec::new(),
    });
    // The setup's answer for a file it finds among its links.
    worker.parts.prepare = |data, _, _, _, _| {
        let own = data.path().join("tools/.setup/makers/a/v1/mods/own.asi");
        Err(SetupError::Mods(Error::Stray(own)))
    };
    let own = root.join("data/tools/.setup/makers/a/v1/mods/own.asi");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::write(&own, b"own").unwrap();
    fs::write(root.join("lamp.asi"), b"lamp").unwrap();
    add(&mut worker, &rx, 1, &root.join("lamp.asi"));

    let refused = play(&mut worker, &rx);
    assert!(matches!(refused, Stage::Failed(_)), "{refused:?}");
    worker.event(Event::OpenMods);
    worker.show();
    assert_eq!(worker.screen.stage, refused, "the mod is still on");
    let key = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Enable(key, false)));
    finish(&mut worker, &rx);
    assert_eq!(worker.screen.stage, Stage::Ready);
    assert_eq!(fs::read(own).unwrap(), b"own");
    worker.quit();
}

#[test]
fn page_folder_and_question_round_trips_discard_both_late_answers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (mut worker, _rx) = worker(&root, Lists::open(&root.join("config")));
    let file = root.join("beam.dll");
    fs::write(&file, b"sample").unwrap();
    for number in 1..=6 {
        worker.event(Event::Mod(ModAction::ChooseFile(number)));
        if number > 3 {
            worker.chosen(worker.choices, Ok(Some(file.clone())));
            assert!(worker.mod_work().is_some());
            worker.event(Event::Mod(ModAction::ChooseFolder(number + 100)));
            worker.event(Event::Mod(ModAction::Confirm(number)));
            assert!(!worker.changing_mod());
        }
        match number {
            1 | 4 => {
                worker.event(Event::OpenBuilds);
                worker.event(Event::OpenMods);
            }
            2 | 5 => {
                worker.change_data_folder(Some(root.join("elsewhere")));
                worker.show();
                worker.change_data_folder(None);
            }
            _ => worker.event(Event::Mod(ModAction::Discard(number))),
        }
        worker.show();
        let before = worker.screen.mods.clone();
        worker.chosen(worker.choices, Ok(Some(file.clone())));
        worker.chosen(worker.choices, Err(PortalError::Gone));
        worker.mod_reply(Reply::Inspected(number, inspected(&file)));
        worker.mod_reply(Reply::Inspected(number, Err(Error::Changed.to_string())));
        worker.event(Event::Mod(ModAction::Confirm(number)));
        worker.show();
        assert_eq!(worker.screen.mods, before);
        assert_eq!(worker.screen.mods.warning, None);
        assert!(!worker.changing_mod());
    }
    for folder in ["data", "elsewhere"] {
        assert_eq!(Store::read(&root.join(folder)).unwrap(), Store::default());
    }
    worker.event(Event::Mod(ModAction::ChooseFile(7)));
    worker.chosen(worker.choices, Ok(Some(file.clone())));
    worker.mod_reply(Reply::Inspected(7, inspected(&file)));
    worker.show();
    let before = worker.screen.mods.clone();
    assert_eq!(before.warning.as_ref().unwrap().request, 7);
    worker.mod_reply(Reply::Inspected(6, Err(Error::Path.to_string())));
    worker.chosen(worker.choices, Err(PortalError::Gone));
    worker.event(Event::Mod(ModAction::Discard(6)));
    worker.show();
    assert_eq!(worker.screen.mods, before);
    worker.quit();
    assert_eq!(Store::read(&root.join("data")).unwrap(), Store::default());
}

#[test]
fn a_cancelled_request_cannot_leave_a_failure_on_the_next_visit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (mut worker, rx) = worker(&root, Lists::open(&root.join("config")));
    let path = root.join("sample.dll");
    fs::write(&path, b"first").unwrap();
    let empty = worker.screen.mods.clone();
    for request in [1, 2] {
        worker.event(Event::Mod(ModAction::ChooseFile(request)));
        if request == 1 {
            worker.chosen(worker.choices, Err(PortalError::Gone));
        } else {
            worker.chosen(worker.choices, Ok(Some(path.clone())));
            worker.mod_reply(Reply::Inspected(request, Err(Error::Changed.to_string())));
        }
        worker.show();
        if request == 1 {
            assert!(worker.screen.mods.typing.is_some());
            assert!(worker.screen.mods.problem.is_none());
        } else {
            assert!(worker.screen.mods.problem.is_some());
        }
        // The reply was already queued when another question took the keyboard.
        worker.event(Event::Mod(ModAction::Discard(request)));
        worker.event(Event::OpenBuilds);
        worker.event(Event::OpenMods);
        worker.show();
        assert_eq!(worker.screen.mods, empty);
    }
    worker.event(Event::Mod(ModAction::ChooseFile(3)));
    worker.chosen(worker.choices, Ok(Some(path.clone())));
    worker.mod_reply(Reply::Inspected(3, inspected(&path)));
    worker.event(Event::Mod(ModAction::Discard(2)));
    worker.event(Event::Mod(ModAction::Confirm(2)));
    assert!(!worker.changing_mod());
    for _ in 0..2 {
        worker.event(Event::Mod(ModAction::Confirm(3)));
    }
    finish(&mut worker, &rx);
    let store = Store::read(&root.join("data")).unwrap();
    let [item] = store.installed() else {
        panic!("one confirmation, one package")
    };
    let data = worker.state.as_mut().unwrap().judge().unwrap();
    assert_eq!(
        fs::read(item.folder(&data).join("sample.dll")).unwrap(),
        b"first"
    );
}

/// A look at the saves and a change of the mods take the same lock: neither begins while the other
/// runs, and none of the saves begins under the hand of a person on the Mods page.
#[test]
fn the_saves_and_the_mods_wait_for_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (mut worker, rx) = worker(&root, Lists::open(&root.join("config")));
    // As after a first game.
    fs::create_dir_all(root.join("data/save-store")).unwrap();
    worker.refresh_saves();
    worker.show();
    assert!(!worker.screen.saves.reading);
    assert_eq!(worker.screen.mods.status, None);

    let file = root.join("beam.dll");
    fs::write(&file, b"sample").unwrap();
    worker.event(Event::Mod(ModAction::ChooseFile(1)));
    worker.chosen(worker.choices, Ok(Some(file.clone())));
    worker.mod_reply(Reply::Inspected(1, inspected(&file)));
    worker.event(Event::Mod(ModAction::Confirm(1)));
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

    worker.event(Event::OpenMods);
    worker.show();
    let card = worker.screen.mods.cards[0].clone();
    assert_eq!((card.enabled, card.problem), (Some(true), None));
    assert_eq!(
        worker.screen.mods.status.as_deref(),
        Some("Checking your saves.")
    );
    worker.event(Event::Mod(ModAction::Enable(card.key.clone(), false)));
    assert!(!worker.changing_mod());
    loop {
        if let Message::Saves(number, answer) = rx.recv_timeout(Duration::from_secs(30)).unwrap() {
            worker.saves_answered(number, *answer);
            break;
        }
    }
    worker.show();
    assert_eq!(worker.screen.saves.state, SaveState::Ready);
    assert_eq!(worker.screen.mods.status, None);
    worker.event(Event::Mod(ModAction::Enable(card.key, false)));
    assert!(worker.changing_mod());
    finish(&mut worker, &rx);
    assert_eq!(worker.screen.mods.cards[0].enabled, Some(false));
    worker.quit();
}

fn entry(id: &str, bytes: &[u8]) -> Value {
    let digest = digest::digest(&digest::SHA256, bytes);
    let hash: String = digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    json!({
        "id": id, "name": id, "line": "Warm light", "credits": "Light kit", "licence": "MIT",
        "files": [{"kind": "plain", "size": bytes.len(), "sha256": hash,
            "addresses": ["https://mods.example/light"], "installed": ["beam.asi"]}]
    })
}

fn refresh(worker: &mut Worker, key: &Key, serial: u64, offers: &[Value]) {
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    list["serial"] = serial.into();
    list["mods"] = Value::Array(offers.to_vec());
    let bytes = serde_json::to_vec(&list).unwrap();
    let signature = key.sign(&bytes);
    let updates = worker.updates.as_ref().unwrap();
    assert_eq!(updates.accept(&bytes, &signature).unwrap(), Accepted::New);
    worker.show();
}

/// A download server that accepts one request and waits until the test releases it.
fn held(
    worker: &mut Worker,
) -> (
    mpsc::Sender<()>,
    mpsc::Receiver<()>,
    std::thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    worker.library.server = Some(listener.local_addr().unwrap());
    let (connected, accepted) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let holding = std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            let _ = connected.send(());
            let _held = released.recv_timeout(Duration::from_secs(30));
            drop(stream);
        }
    });
    (release, accepted, holding)
}

#[test]
fn a_list_refresh_keeps_an_in_flight_install_on_its_own_entry() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let key = Key::new("mod-list");
    let lists = Lists::open_from(&root.join("config"), &key.public, LIST).unwrap();
    let (mut worker, rx) = worker(&root, lists);
    let (release, accepted, holding) = held(&mut worker);
    let listed = entry("light", b"listed");
    refresh(&mut worker, &key, 1, std::slice::from_ref(&listed));
    let install = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(install)));
    worker.show();
    accepted.recv_timeout(Duration::from_secs(30)).unwrap();
    refresh(&mut worker, &key, 2, std::slice::from_ref(&listed));
    let card = &worker.screen.mods.cards[0];
    assert!(card.work.is_some(), "the busy state stays on its entry");
    assert!(card.cancel, "the download can still be cancelled");
    drop(release);
    holding.join().unwrap();
    finish(&mut worker, &rx);
    assert!(
        worker.screen.mods.cards[0].problem.is_some(),
        "the failure sentence stays on its entry"
    );
    refresh(&mut worker, &key, 3, &[]);
    assert_eq!(worker.screen.mods.cards, Vec::new());
    assert!(worker.screen.mods.problem.is_some());
}

#[test]
fn a_failed_install_whose_entry_left_the_list_is_named_on_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let key = Key::new("mod-list");
    let lists = Lists::open_from(&root.join("config"), &key.public, LIST).unwrap();
    let (mut worker, rx) = worker(&root, lists);
    let (release, accepted, holding) = held(&mut worker);
    refresh(&mut worker, &key, 1, &[entry("light", b"listed")]);
    let install = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(install)));
    worker.show();
    accepted.recv_timeout(Duration::from_secs(30)).unwrap();
    refresh(&mut worker, &key, 2, &[]);
    assert_eq!(worker.screen.mods.cards, Vec::new());
    drop(release);
    holding.join().unwrap();
    finish(&mut worker, &rx);
    assert!(worker.screen.mods.problem.is_some());
}

#[test]
fn an_edited_listed_mod_is_removed_and_installed_again_from_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let key = Key::new("mod-list");
    let lists = Lists::open_from(&root.join("config"), &key.public, LIST).unwrap();
    let (mut worker, rx) = worker(&root, lists);
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    refresh(&mut worker, &key, 1, &[entry("light", b"listed")]);
    let loads = root.join("data/tools/.mods/current/active/beam.asi");
    let view = || mods::active(&mods::Tools::find(&root.join("data")).unwrap());
    for round in 0..2 {
        let install = worker.screen.mods.cards[0].key.clone();
        worker.event(Event::Mod(ModAction::Install(install)));
        finish(&mut worker, &rx);
        assert_eq!(worker.screen.mods.consent, None, "Linux asks nothing");
        let card = worker.screen.mods.cards[0].clone();
        assert_eq!((card.enabled, card.problem), (Some(true), None));
        assert_eq!(fs::read(&loads).unwrap(), b"listed");
        view().unwrap();
        if round == 0 {
            fs::write(&loads, b"edited").unwrap();
            assert!(matches!(view(), Err(Error::Edited(name)) if name == "light"));
            worker.event(Event::Mod(ModAction::Remove(card.key)));
            finish(&mut worker, &rx);
            let card = &worker.screen.mods.cards[0];
            assert_eq!((card.enabled, card.problem.as_ref()), (None, None));
            view().unwrap();
        }
    }
}

#[test]
fn catalogue_refresh_never_redirects_an_action_or_claims_a_local_copy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let key = Key::new("mod-list");
    let lists = Lists::open_from(&root.join("config"), &key.public, LIST).unwrap();
    let (mut worker, rx) = worker(&root, lists);
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let folder = root.join("light");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("beam.asi"), b"local").unwrap();
    worker.event(Event::Mod(ModAction::ChooseFolder(1)));
    worker.chosen(worker.choices, Ok(Some(folder.clone())));
    worker.mod_reply(Reply::Inspected(1, inspected(&folder)));
    worker.event(Event::Mod(ModAction::Confirm(1)));
    finish(&mut worker, &rx);
    let local = worker.screen.mods.cards[0].clone();
    assert_eq!(local.enabled, Some(true));
    let mut listed = entry("light", b"listed");
    let invalid = json!({"id": "broken"});
    let other = entry("amber", b"wrong!");
    refresh(&mut worker, &key, 1, &[listed.clone(), invalid, other]);
    let cards = &worker.screen.mods.cards;
    assert_eq!(
        cards
            .iter()
            .map(|c| (c.name.as_str(), c.enabled))
            .collect::<Vec<_>>(),
        [("light", None), ("amber", None), ("light", Some(true))]
    );
    let stale = cards[0].key.clone();
    assert_ne!(stale, local.key);
    let fail = cards[1].key.clone();
    worker.event(Event::Mod(ModAction::Install(fail)));
    worker.show();
    let cards = &worker.screen.mods.cards;
    assert_eq!(
        cards
            .iter()
            .map(|card| card.work.is_some())
            .collect::<Vec<_>>(),
        [false, true, false]
    );
    finish(&mut worker, &rx);
    assert_eq!(
        worker
            .screen
            .mods
            .cards
            .iter()
            .map(|card| card.problem.is_some())
            .collect::<Vec<_>>(),
        [false, true, false]
    );
    refresh(
        &mut worker,
        &key,
        2,
        &[listed.clone(), entry("amber", b"listed")],
    );
    worker.event(Event::Mod(ModAction::Install(stale)));
    assert!(!worker.changing_mod());
    assert!(worker.screen.mods.cards[1].problem.is_none());
    let install = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(install.clone())));
    worker.event(Event::Mod(ModAction::Install(install)));
    worker.show();
    let cards = &worker.screen.mods.cards;
    assert!(cards[0].work.is_some());
    assert_eq!(cards[2], local);
    finish(&mut worker, &rx);
    let cards = &worker.screen.mods.cards;
    assert_eq!(
        (cards[0].enabled, cards[2].enabled),
        (Some(false), Some(true))
    );
    assert!(cards[0].problem.is_some());
    assert_eq!(cards[2].problem, None);
    let turn_off = cards[2].key.clone();
    let old = cards[0].clone();
    listed["licence"] = "ISC".into();
    listed["credits"] = "New kit".into();
    listed["files"][0]["addresses"] = json!(["https://mods.example/moved"]);
    refresh(&mut worker, &key, 3, &[listed.clone()]);
    let cards = &worker.screen.mods.cards;
    assert_eq!(cards[0].key, old.key);
    assert_eq!(cards[0].credits, "ISC  /  New kit");
    assert_eq!(cards[0].enabled, Some(false));
    worker.event(Event::Mod(ModAction::Enable(turn_off, false)));
    finish(&mut worker, &rx);
    let data = worker.state.as_mut().unwrap().judge().unwrap();
    let store = Store::read(data.path()).unwrap();
    let local = store
        .installed()
        .iter()
        .find(|item| item.is_local())
        .unwrap();
    assert!(!local.enabled());
    assert_eq!(
        fs::read(local.folder(&data).join("beam.asi")).unwrap(),
        b"local"
    );
    let tools = mods::Tools::find(data.path()).unwrap();
    let view = mods::active(&tools).unwrap().unwrap();
    assert_eq!(fs::read_dir(&view).unwrap().count(), 0);
    let on = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Enable(on, true)));
    finish(&mut worker, &rx);
    assert_eq!(fs::read(view.join("beam.asi")).unwrap(), b"listed");
    listed["name"] = "Dawn".into();
    refresh(&mut worker, &key, 4, &[listed]);
    let [owner, blocked] = &worker.screen.mods.cards[..] else {
        panic!("the listed mod and the local one")
    };
    assert_eq!((owner.name.as_str(), owner.enabled), ("Dawn", Some(true)));
    assert_eq!(
        (blocked.name.as_str(), blocked.enabled),
        ("light", Some(false))
    );
    assert_ne!(owner.source, blocked.source);
    let problem = blocked.problem.as_ref().unwrap();
    assert!(problem.contains("Dawn"), "{problem}");
    assert!(problem.contains("beam.asi"), "{problem}");
    refresh(&mut worker, &key, 5, &[entry("light", b"second")]);
    let cards = &worker.screen.mods.cards;
    assert_eq!(cards[0].enabled, Some(true));
    assert!(cards[0].update);
    refresh(&mut worker, &key, 6, &[]);
    worker.library.server = None;
    let cards = &worker.screen.mods.cards;
    let remove = cards[1].key.clone();
    worker.event(Event::Mod(ModAction::Remove(remove)));
    finish(&mut worker, &rx);
    let on = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Enable(on, true)));
    finish(&mut worker, &rx);
    assert_eq!(fs::read(view.join("beam.asi")).unwrap(), b"local");
    assert_eq!(fs::read(folder.join("beam.asi")).unwrap(), b"local");
}

/// ML-13: a helper has no card, no group and no chip, and a listed card keeps its group and maker.
#[test]
fn a_helper_gets_no_card_and_a_listed_mod_keeps_its_group_and_maker() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let key = Key::new("mod-list");
    let lists = Lists::open_from(&root.join("config"), &key.public, LIST).unwrap();
    let (mut worker, _rx) = worker(&root, lists);
    let mut helper = entry("hook", b"hooklib");
    helper.as_object_mut().unwrap().remove("line");
    helper["name"] = "Shared hook".into();
    let mut lamp = entry("lamp", b"listed");
    lamp["name"] = "Lamp kit".into();
    lamp["group"] = "Driving".into();
    lamp["maker"] = "Alder Works".into();
    lamp["needs"] = json!(["hook"]);
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    list["serial"] = 1.into();
    list["helpers"] = json!([helper]);
    list["mods"] = json!([lamp]);
    let bytes = serde_json::to_vec(&list).unwrap();
    let signature = key.sign(&bytes);
    let updates = worker.updates.as_ref().unwrap();
    assert_eq!(updates.accept(&bytes, &signature).unwrap(), Accepted::New);
    worker.show();
    let cards = &worker.screen.mods.cards;
    let [card] = &cards[..] else {
        panic!("one card: {cards:?}")
    };
    assert_eq!(card.id, "lamp");
    assert_eq!(card.name, "Lamp kit");
    assert_eq!(card.group, "Driving");
    assert_eq!(card.maker, "Alder Works");
    assert!(!card.tested);
    assert!(
        cards
            .iter()
            .all(|card| card.name != "Shared hook" && card.id != "hook")
    );
}

/// Takes the built-in list with these mods, the helper "hook" and one entry in `dropped` against
/// the mod "light", as a check that accepted it does. Nothing is shown yet.
fn drop_light(worker: &mut Worker, root: &Path, offers: &[Value], reason: &str) {
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    let mut hook = entry("hook", b"listed");
    hook.as_object_mut().unwrap().remove("line");
    hook["files"][0]["installed"] = json!(["hook.dll"]);
    list["helpers"] = json!([hook]);
    list["mods"] = Value::Array(offers.to_vec());
    list["dropped"] = json!([{
        "kind": "mod", "id": "light", "reason": reason, "text": "It reads your files.",
    }]);
    let config = root.join("config");
    let key = Lists::open(&config).trusted_key().to_owned();
    let lists = Lists::open_from(&config, &key, &list.to_string()).unwrap();
    let updates = Updates::start(lists, &config, None, false, |_| {}).unwrap();
    worker.updates = Some(Arc::new(updates));
}

/// The system check's answer, which Play waits for.
fn nothing_found() -> Report {
    Report {
        cards: Vec::new(),
        card: None,
        wayland: None,
        memory: None,
        threads: None,
        display: None,
        system: SystemFacts::default(),
        problems: Vec::new(),
    }
}

/// A window with the listed mod "light" and the added mod "lamp.asi" on, which bring no file of
/// the same name.
fn light_and_lamp(root: &Path) -> (Worker, mpsc::Receiver<Message>) {
    let (mut worker, rx) = worker(root, Lists::open(&root.join("config")));
    worker.report = Some(nothing_found());
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    drop_light(&mut worker, root, &[entry("light", b"listed")], "broken");
    worker.show();
    let install = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(install)));
    finish(&mut worker, &rx);
    let lamp = root.join("lamp.asi");
    fs::write(&lamp, b"lamp").unwrap();
    add(&mut worker, &rx, 1, &lamp);
    assert_eq!(
        switches(root),
        [("light".into(), true), ("lamp.asi".into(), true)]
    );
    (worker, rx)
}

/// Each installed mod's name and switch, as the disk has them.
fn switches(root: &Path) -> Vec<(String, bool)> {
    let store = Store::read(&root.join("data")).unwrap();
    let installed = store.installed().iter();
    let switches = installed.map(|item| (item.name().to_owned(), item.enabled()));
    switches.collect()
}

/// A mod the list calls malware goes off by itself once the list is taken and stays off, with why
/// on its card; the others work on, and its maker's next package can be installed and turned on.
#[test]
fn a_mod_the_list_blocks_goes_off_and_only_another_package_of_it_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (mut worker, rx) = light_and_lamp(&root);
    let light_off = [("light".to_owned(), false), ("lamp.asi".to_owned(), true)];

    for reason in ["broken", "discontinued"] {
        drop_light(&mut worker, &root, &[], reason);
        worker.show();
        assert!(!worker.changing_mod(), "{reason} changes no switch");
        let card = &worker.screen.mods.cards[0];
        assert_eq!(card.line, "It reads your files.");
        assert_eq!((card.enabled, &card.problem), (Some(true), &None));
    }

    drop_light(&mut worker, &root, &[], "malware");
    worker.show();
    finish(&mut worker, &rx);
    assert_eq!(switches(&root), light_off);
    let card = worker.screen.mods.cards[0].clone();
    let blocked = Some(crate::ui::words::blocked("It reads your files."));
    assert_eq!((card.enabled, &card.problem), (Some(false), &blocked));
    worker.event(Event::Mod(ModAction::Enable(card.key, true)));
    assert!(!worker.changing_mod(), "its switch cannot be turned on");
    assert_eq!(switches(&root), light_off);

    let server = Server::of(b"mended");
    worker.library.server = Some(server.door);
    drop_light(&mut worker, &root, &[entry("light", b"mended")], "malware");
    worker.show();
    let card = worker.screen.mods.cards[0].clone();
    assert_eq!((card.update, card.problem), (true, blocked));
    worker.event(Event::Mod(ModAction::Update(card.key)));
    finish(&mut worker, &rx);
    let card = worker.screen.mods.cards[0].clone();
    assert_eq!((card.enabled, &card.problem), (Some(false), &None));
    worker.event(Event::Mod(ModAction::Enable(card.key, true)));
    finish(&mut worker, &rx);
    assert_eq!(worker.screen.mods.cards[0].enabled, Some(true));
}

/// A blocked mod goes off alone: a helper's file it shares stays loaded for the mod that needs it
/// too, and the mod it held off by a file both bring can go on.
#[test]
fn a_blocked_mod_leaves_the_files_it_shares_to_the_other_mods() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (mut worker, rx) = worker(&root, Lists::open(&root.join("config")));
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let hooked = |id: &str, file: &str| {
        let mut offer = entry(id, b"listed");
        offer["needs"] = json!(["hook"]);
        offer["files"][0]["installed"] = json!([file]);
        offer
    };
    let shade = hooked("shade", "shade.asi");
    let offers = [hooked("light", "beam.asi"), shade.clone()];
    drop_light(&mut worker, &root, &offers, "malware");
    worker.show();
    for at in 0..offers.len() {
        let install = worker.screen.mods.cards[at].key.clone();
        worker.event(Event::Mod(ModAction::Install(install)));
        finish(&mut worker, &rx);
    }
    let beam = root.join("beam.asi");
    fs::write(&beam, b"mine").unwrap();
    add(&mut worker, &rx, 1, &beam);
    let states = |light, shade, beam| {
        [("light", light), ("shade", shade), ("beam.asi", beam)]
            .map(|(name, on)| (name.to_owned(), on))
    };
    assert_eq!(switches(&root), states(true, true, false));
    let loads = |name: &str| {
        let view = root.join("data/tools/.mods/current/active");
        fs::read(view.join(name)).ok()
    };
    assert_eq!(loads("beam.asi").as_deref(), Some(&b"listed"[..]));

    drop_light(&mut worker, &root, &[shade], "malware");
    worker.show();
    finish(&mut worker, &rx);
    assert_eq!(switches(&root), states(false, true, false));
    assert_eq!(loads("beam.asi"), None);
    for name in ["shade.asi", "hook.dll"] {
        assert_eq!(loads(name).as_deref(), Some(&b"listed"[..]), "{name}");
    }

    let mut cards = worker.screen.mods.cards.iter();
    let card = cards.find(|card| card.name == "beam.asi").unwrap();
    assert_eq!(card.problem, None);
    let key = card.key.clone();
    worker.event(Event::Mod(ModAction::Enable(key, true)));
    finish(&mut worker, &rx);
    assert_eq!(switches(&root), states(false, true, true));
    assert_eq!(loads("beam.asi").as_deref(), Some(&b"mine"[..]));
}

/// Play turns a blocked mod off itself where the window has not got to it, its file gone or not.
#[test]
fn play_turns_a_blocked_mod_off_before_its_setup() {
    for gone in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (mut worker, rx) = light_and_lamp(&root);
        if gone {
            let package = root.join("data/tools/.mods/current/active/beam.asi");
            fs::remove_file(package.canonicalize().unwrap()).unwrap();
        }
        drop_light(&mut worker, &root, &[], "malware");
        play(&mut worker, &rx);
        assert_eq!(
            switches(&root),
            [("light".to_owned(), false), ("lamp.asi".to_owned(), true)],
            "gone: {gone}"
        );
    }
}

/// Another window took a list while this one kept the focus: a press of Play turns off what the
/// list calls malware before the start.
#[test]
fn play_turns_a_mod_off_by_the_list_another_window_took() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = root.join("config");
    let key = crate::engine::update::tests::Key::new();
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    list["serial"] = 1.into();
    list["mods"] = json!([entry("light", b"listed")]);
    let older = list.to_string();
    let open = || Lists::open_from(&config, &key.public, &older).unwrap();
    let (mut worker, rx) = worker(&root, open());
    worker.report = Some(nothing_found());
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let install = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(install)));
    finish(&mut worker, &rx);
    assert_eq!(switches(&root), [("light".to_owned(), true)]);

    list["serial"] = 2.into();
    list["mods"] = json!([]);
    list["dropped"] = json!([{
        "kind": "mod", "id": "light", "reason": "malware", "text": "It reads your files.",
    }]);
    let newer = serde_json::to_vec(&list).unwrap();
    let taken = open().accept(&newer, &key.sign(&newer));
    assert_eq!(taken.unwrap(), Accepted::New);
    play(&mut worker, &rx);
    assert_eq!(switches(&root), [("light".to_owned(), false)]);
}

/// An old record with two listed items of one id: the leftover card shows the listed name and
/// maker and offers no UPDATE.
#[test]
fn an_old_duplicate_record_of_a_listed_id_keeps_the_listed_name_and_maker() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut lamp = entry("light", b"listed");
    lamp["name"] = "Lamp kit".into();
    lamp["maker"] = "Alder Works".into();
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    list["serial"] = 1.into();
    list["mods"] = json!([lamp]);
    let built_in = list.to_string();
    let lists = Lists::open_from(
        &root.join("config"),
        "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby",
        &built_in,
    )
    .unwrap();
    let (mut worker, rx) = worker(&root, lists);
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let install = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(install)));
    finish(&mut worker, &rx);
    assert_eq!(
        Store::read(&root.join("data")).unwrap().installed().len(),
        1
    );

    let index = root.join("data/tools/.mods/current/installed.json");
    let mut value: Value = serde_json::from_str(&fs::read_to_string(&index).unwrap()).unwrap();
    let slot = value["installed"][0]["slot"].as_str().unwrap().to_owned();
    let mut older = value["installed"][0].clone();
    older["slot"] = json!("pkg-old");
    older["enabled"] = json!(false);
    older["name"] = json!("Old name");
    for record in [&mut value["installed"][0], &mut older] {
        record["origin"]["Listed"]["package"] = json!("00".repeat(32));
    }
    value["installed"].as_array_mut().unwrap().push(older);
    fs::write(&index, value.to_string()).unwrap();
    let old_package = root.join("data/tools/.mods/pkg-old");
    fs::create_dir_all(&old_package).unwrap();
    fs::copy(
        root.join("data/tools/.mods").join(&slot).join("beam.asi"),
        old_package.join("beam.asi"),
    )
    .unwrap();

    worker.event(Event::OpenMods);
    worker.show();
    let cards = &worker.screen.mods.cards;
    assert_eq!(cards.len(), 2, "{cards:?}");
    let paired = &cards[0];
    let leftover = &cards[1];
    assert_eq!((paired.name.as_str(), paired.update), ("Lamp kit", true));
    assert_eq!(paired.maker, "Alder Works");
    assert_eq!(leftover.id, "light");
    assert_eq!(
        (leftover.name.as_str(), leftover.maker.as_str()),
        ("Lamp kit", "Alder Works")
    );
    assert_eq!(leftover.source, crate::ui::words::MOD_CURATED);
    assert_ne!(leftover.source, crate::ui::words::MOD_DELISTED);
    assert!(!leftover.update);
    assert_eq!(leftover.enabled, Some(false));

    let remove = leftover.key.clone();
    worker.event(Event::Mod(ModAction::Remove(remove)));
    finish(&mut worker, &rx);
    assert_eq!(worker.screen.mods.cards.len(), 1);
}

/// A conflict is one sentence per owner, naming the first file and how many more; turning the
/// blocked mod on shows that sentence alone; the origin shows only when two installed mods share a
/// name.
#[test]
fn a_conflict_names_its_owner_once_with_the_first_file_and_more() {
    {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (mut worker, rx) = worker(&root, Lists::open(&root.join("config")));
        for (number, name) in [(1, "one"), (2, "two")] {
            let folder = root.join(name);
            fs::create_dir_all(&folder).unwrap();
            for file in ["shared.asi", "z1.txt", "z2.txt"] {
                fs::write(folder.join(file), format!("{name} {file}")).unwrap();
            }
            add_folder(&mut worker, &rx, number, &folder);
        }
        let problem = |worker: &Worker, at: usize| worker.screen.mods.cards[at].problem.clone();
        let sentence = "one already uses shared.asi and 2 more of its files.";
        assert_eq!(problem(&worker, 1).as_deref(), Some(sentence));
        let key = worker.screen.mods.cards[1].key.clone();
        worker.event(Event::Mod(ModAction::Enable(key, true)));
        finish(&mut worker, &rx);
        assert_eq!(worker.screen.mods.cards[1].enabled, Some(false));
        assert_eq!(problem(&worker, 1).as_deref(), Some(sentence));
    }

    // Two installed mods with one name: the sentence says whose files hold the place.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut lamp = entry("light", b"listed");
    lamp["name"] = "kit".into();
    lamp["files"][0]["installed"] = json!(["shared.asi"]);
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    list["serial"] = 1.into();
    list["mods"] = json!([lamp]);
    let lists = Lists::open_from(
        &root.join("config"),
        "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby",
        &list.to_string(),
    )
    .unwrap();
    let (mut worker, rx) = worker(&root, lists);
    let folder = root.join("kit");
    fs::create_dir_all(&folder).unwrap();
    for file in ["shared.asi", "local.txt"] {
        fs::write(folder.join(file), format!("local {file}")).unwrap();
    }
    add_folder(&mut worker, &rx, 1, &folder);
    let server = Server::of(b"listed");
    worker.library.server = Some(server.door);
    let install = worker.screen.mods.cards[0].key.clone();
    worker.event(Event::Mod(ModAction::Install(install)));
    finish(&mut worker, &rx);
    let listed = worker
        .screen
        .mods
        .cards
        .iter()
        .find(|card| card.id == "light")
        .expect("the listed card");
    assert_eq!(
        listed.problem.as_deref(),
        Some("kit (local) already uses shared.asi.")
    );
}

/// MW-15: the folder larp loads mods of its own from holds only `.dll` and `.asi` files
/// directly in it, in any case of letters; no folder, a file where it should be, or only other
/// files gives none.
#[test]
fn the_other_mods_folder_counts_only_code_files_directly_in_it() {
    use super::mods::{count_code_files, other_folder_in};
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    assert_eq!(other_folder_in(None), None);
    assert_eq!(other_folder_in(Some(std::ffi::OsStr::new(""))), None);
    assert_eq!(
        other_folder_in(Some(std::ffi::OsStr::new("relative"))),
        None
    );
    // No folder at all.
    assert_eq!(other_folder_in(Some(base.as_os_str())), None);
    let folder = base.join("larp").join("mods");
    fs::create_dir_all(&folder).unwrap();
    // Nothing in it.
    assert_eq!(other_folder_in(Some(base.as_os_str())), None);
    // Only a text file.
    fs::write(folder.join("notes.txt"), b"note").unwrap();
    assert_eq!(other_folder_in(Some(base.as_os_str())), None);
    // One code file.
    fs::write(folder.join("one.dll"), b"code").unwrap();
    let found = other_folder_in(Some(base.as_os_str())).unwrap();
    assert_eq!((found.folder, found.count), (folder.clone(), 1));
    // More: an `.asi`, one upper-case ending, a text file, a folder with a code file inside and
    // a folder named like one.
    fs::write(folder.join("two.asi"), b"code").unwrap();
    fs::write(folder.join("THREE.DLL"), b"code").unwrap();
    fs::write(folder.join("readme.txt"), b"text").unwrap();
    fs::create_dir_all(folder.join("nested")).unwrap();
    fs::write(folder.join("nested/four.asi"), b"code").unwrap();
    fs::create_dir_all(folder.join("dir.dll")).unwrap();
    assert_eq!(other_folder_in(Some(base.as_os_str())).unwrap().count, 3);
    assert_eq!(count_code_files(&folder), Some(3));
    // A path that cannot be read as a folder: `larp/mods` is a file.
    fs::remove_dir_all(&folder).unwrap();
    fs::write(&folder, b"not a folder").unwrap();
    assert_eq!(other_folder_in(Some(base.as_os_str())), None);
}

/// MW-15: the count is read whenever the Mods page opens, and the line is there in its place.
#[test]
fn the_mods_page_reads_the_other_folder_when_it_opens() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (mut worker, _rx) = worker(&root, Lists::open(&root.join("config")));
    let base = root.join("localappdata");
    let folder = base.join("larp").join("mods");
    fs::create_dir_all(&folder).unwrap();
    worker.library.other_door = Some(base);
    worker.event(Event::OpenMods);
    worker.show();
    assert_eq!(worker.screen.mods.other_mods, None);
    fs::write(folder.join("one.dll"), b"code").unwrap();
    worker.event(Event::OpenMods);
    worker.show();
    assert_eq!(worker.screen.mods.other_mods, Some(1));
    fs::write(folder.join("two.asi"), b"code").unwrap();
    worker.event(Event::OpenMods);
    worker.show();
    assert_eq!(worker.screen.mods.other_mods, Some(2));
    fs::remove_file(folder.join("one.dll")).unwrap();
    fs::remove_file(folder.join("two.asi")).unwrap();
    fs::write(folder.join("notes.txt"), b"text").unwrap();
    worker.event(Event::OpenMods);
    worker.show();
    assert_eq!(worker.screen.mods.other_mods, None);
    worker.quit();
}
