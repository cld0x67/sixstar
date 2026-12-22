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
use super::{Event, Message, PortalError, Worker};
use crate::engine::list::{Accepted, Lists};
use crate::engine::mods::{self, Error, Store};
use crate::engine::setup::tests::Key;
use crate::engine::test_server::Server;
use crate::engine::update::Updates;
use crate::ui::SaveState;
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

fn finish(worker: &mut Worker, rx: &mpsc::Receiver<Message>) {
    while worker.changing_mod() {
        if let Message::Mod(reply) = rx.recv_timeout(Duration::from_secs(30)).unwrap() {
            worker.mod_reply(reply);
        }
    }
    worker.show();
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
            worker.mod_reply(Reply::Chosen(number, Ok(Some(file.clone()))));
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
        worker.mod_reply(Reply::Chosen(number, Ok(Some(file.clone()))));
        worker.mod_reply(Reply::Chosen(number, Err(PortalError::Gone)));
        worker.mod_reply(Reply::Inspected(number, mods::inspect(&file)));
        worker.mod_reply(Reply::Inspected(number, Err(Error::Changed)));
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
    worker.mod_reply(Reply::Chosen(7, Ok(Some(file.clone()))));
    worker.mod_reply(Reply::Inspected(7, mods::inspect(&file)));
    worker.show();
    let before = worker.screen.mods.clone();
    assert_eq!(before.warning.as_ref().unwrap().request, 7);
    worker.mod_reply(Reply::Inspected(6, Err(Error::Path)));
    worker.mod_reply(Reply::Chosen(7, Err(PortalError::Gone)));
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
            worker.mod_reply(Reply::Chosen(request, Err(PortalError::Gone)));
        } else {
            worker.mod_reply(Reply::Chosen(request, Ok(Some(path.clone()))));
            worker.mod_reply(Reply::Inspected(request, Err(Error::Changed)));
        }
        worker.show();
        assert!(worker.screen.mods.problem.is_some());
        // The reply was already queued when another question took the keyboard.
        worker.event(Event::Mod(ModAction::Discard(request)));
        worker.event(Event::OpenBuilds);
        worker.event(Event::OpenMods);
        worker.show();
        assert_eq!(worker.screen.mods, empty);
    }
    worker.event(Event::Mod(ModAction::ChooseFile(3)));
    worker.mod_reply(Reply::Chosen(3, Ok(Some(path.clone()))));
    worker.mod_reply(Reply::Inspected(3, mods::inspect(&path)));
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
    worker.mod_reply(Reply::Chosen(1, Ok(Some(file.clone()))));
    worker.mod_reply(Reply::Inspected(1, mods::inspect(&file)));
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
    worker.mod_reply(Reply::Chosen(1, Ok(Some(folder.clone()))));
    worker.mod_reply(Reply::Inspected(1, mods::inspect(&folder)));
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
    assert_eq!(worker.screen.mods.cards[0].enabled, None);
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
