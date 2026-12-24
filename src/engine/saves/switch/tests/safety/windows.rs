use std::cell::Cell;
use std::fs;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::super::chosen_game;
use super::{Build, Drive, Kind, Step, during};
use crate::engine::launch;
use crate::engine::state::{DataFolderError, StartError};

fn open_writer(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .custom_flags(0x0200_0000 | 0x0020_0000)
        .open(path)
}

/// Runs `run` while `folder` is open for writing, as a rename into it by another program opens it,
/// and counts the waits for it. One that `lets_go` does so at the first wait.
fn while_written<T>(folder: &Path, lets_go: bool, run: impl FnOnce() -> T) -> (T, u32) {
    let mut writer = Some(open_writer(folder).unwrap());
    let waits = Rc::new(Cell::new(0_u32));
    let seen = Rc::clone(&waits);
    let written = folder.to_owned();
    let result = during(
        move |step, path| {
            if step == Step::InUse && path == written {
                seen.set(seen.get().saturating_add(1));
                if lets_go {
                    drop(writer.take());
                }
            }
            Ok(())
        },
        run,
    );
    (result, waits.get())
}

#[test]
fn a_windows_lock_probe_shares_access_but_cannot_replace_the_lock() {
    let drive = Drive::new();
    let data = &drive.folders.data;
    let lock = launch::lock::GameLock::take(data).unwrap().unwrap();
    assert!(launch::is_running(data).unwrap());
    fs::rename(data.join("game.lock"), data.join("displaced")).unwrap_err();
    assert!(launch::lock::GameLock::take(data).unwrap().is_none());
    drop(lock);
    assert!(!launch::is_running(data).unwrap());
    fs::rename(data.join("game.lock"), data.join("displaced")).unwrap();
}

/// Takes over a second: the walk waits for a writer that stays before it is refused.
#[test]
fn a_windows_writer_and_a_save_walk_cannot_share_an_ancestor() {
    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v1");
    let ancestor = store.root();
    let writer = open_writer(&ancestor).unwrap();
    let failure = store.backup(&build, Kind::Manual).unwrap_err();
    let super::Error::File(denied) = failure else {
        panic!("the walk must hit the open writer: {failure:?}");
    };
    assert_eq!(denied.raw_os_error(), Some(32));
    assert!(!store.base().try_exists().unwrap());
    drop(writer);
    let reached = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reached);
    let victim = ancestor.clone();
    let chosen = during(
        move |step, path| {
            if step == Step::Read && path.ends_with("saves/slot") && !seen.replace(true) {
                let denied = open_writer(&victim).unwrap_err();
                assert_eq!(denied.raw_os_error(), Some(32));
            }
            Ok(())
        },
        || store.backup(&build, Kind::Manual),
    );
    assert!(reached.get());
    let chosen = chosen.unwrap().unwrap();
    fs::write(&drive.slot, b"current").unwrap();
    store.restore(&chosen).unwrap();
    assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");
    assert_eq!(
        super::receipts(&store),
        [
            (Kind::Safety, b"current".to_vec()),
            (Kind::Manual, b"wanted".to_vec()),
        ]
    );
    drop(open_writer(&ancestor).unwrap());
}

#[test]
fn a_windows_writer_that_lets_go_stops_neither_a_claim_nor_a_backup() {
    let drive = Drive::new();
    let data = drive.store().data.path().to_owned();
    let (store, waits) = while_written(data.parent().unwrap(), true, || drive.store());
    assert_eq!(waits, 1);

    let build = Build::official("v1");
    let (backup, waits) = while_written(&store.root(), true, || store.backup(&build, Kind::Manual));
    assert_eq!(waits, 1);
    backup.unwrap().unwrap();
    assert_eq!(
        super::receipts(&store),
        [(Kind::Manual, b"wanted".to_vec())]
    );
}

/// Takes over a second: the first claim waits as long as a person would.
#[test]
fn a_windows_writer_that_stays_refuses_the_claim_and_is_waited_for_once() {
    let drive = Drive::new();
    let data = drive.store().data.path().to_owned();
    let above = data.parent().unwrap();
    let mut state = chosen_game(&drive.folders);
    let mut refused = || {
        let (claim, waits) = while_written(above, false, || state.judge());
        match claim {
            Err(StartError::DataFolder(DataFolderError::Io { path, source })) => {
                assert_eq!(path, data);
                assert_eq!(source.raw_os_error(), Some(32));
            }
            other => panic!("the claim must hit the open writer: {other:?}"),
        }
        waits
    };

    let start = Instant::now();
    assert_ne!(refused(), 0);
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(refused(), 0);

    // Once it was free, the next writer is waited for again.
    state.judge().unwrap();
    drop(state);
    let (_store, waits) = while_written(above, true, || drive.store());
    assert_eq!(waits, 1);
}

#[test]
fn a_windows_backup_pins_every_ancestor_until_the_call_returns() {
    for step in [Step::Read, Step::Create, Step::BeforeRename] {
        let drive = Drive::new();
        let store = drive.store();
        let outside = drive.folders.data.with_file_name("outside");
        fs::create_dir_all(outside.join("saves")).unwrap();
        fs::write(outside.join("saves/slot"), b"outside").unwrap();
        let ancestor = if step == Step::Read {
            store.root()
        } else {
            store.base()
        };
        let victim = ancestor.clone();
        let reached = Rc::new(Cell::new(false));
        let seen = Rc::clone(&reached);
        let build = Build::official("v1");
        let backup = during(
            move |event, path| {
                if event == step
                    && path.starts_with(&victim)
                    && (step == Step::BeforeRename || path.ends_with("saves/slot"))
                    && !seen.replace(true)
                {
                    fs::rename(&victim, victim.with_file_name("moved")).unwrap_err();
                }
                Ok(())
            },
            || store.backup(&build, Kind::Manual),
        )
        .unwrap()
        .unwrap();
        assert!(reached.get());
        assert_eq!(
            fs::read(backup.contents().join("saves/slot")).unwrap(),
            b"wanted"
        );
        fs::rename(&ancestor, ancestor.with_file_name("moved")).unwrap();
        junction::create(&outside, &ancestor).unwrap();
        store.backup(&build, Kind::Manual).unwrap_err();
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
        assert_eq!(fs::read(outside.join("saves/slot")).unwrap(), b"outside");
        junction::delete(&ancestor).unwrap();
    }
}

/// A sharing violation from another program holding a file open without sharing its deletion is a
/// refusal the next look tries again: a backup reports itself made whether the removal in `retired`
/// or the move into it was refused, and the backup stays for the next look.
#[test]
fn a_windows_sharing_violation_leaves_the_retired_backup_for_the_next_look() {
    for refusal in ["unlink", "rename"] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v3");
        store.backup(&build, Kind::Manual).unwrap().unwrap();
        for bytes in ["two", "three", "four", "five"] {
            fs::write(&drive.slot, bytes).unwrap();
            store.backup(&build, Kind::Manual).unwrap().unwrap();
        }
        fs::write(&drive.slot, b"six").unwrap();
        let trash = store.base().join("retired");
        let watched = trash.clone();
        let backup = during(
            move |step, path| match refusal {
                "unlink" => {
                    if step == Step::Unlink && path.starts_with(&watched) {
                        return Err(io::Error::from_raw_os_error(32));
                    }
                    Ok(())
                }
                _ => {
                    if step == Step::BeforeRename && path == watched {
                        return Err(io::Error::from_raw_os_error(32));
                    }
                    Ok(())
                }
            },
            || store.backup(&build, Kind::Manual),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            fs::read(backup.contents().join("saves/slot")).unwrap(),
            b"six"
        );
        if refusal == "unlink" {
            assert!(trash.is_dir(), "the refused removal leaves retired");
            assert_eq!(store.backups().unwrap().len(), 5);
        } else {
            assert!(!trash.exists(), "the refused move leaves retired empty");
            assert_eq!(store.backups().unwrap().len(), 6);
        }
        store.check().unwrap();
        assert!(!trash.exists(), "the next look clears retired");
    }
}
