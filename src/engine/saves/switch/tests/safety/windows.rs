use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;

use super::super::chosen_game;
use super::{Build, Drive, Error, Folders, Interrupted, Kind, Step, during, open};
use crate::engine::find::CONFIG_FILE;
use crate::engine::launch;
use crate::engine::state::long_paths::{child_without_long_paths, long_root};
use crate::engine::state::{DataFolderError, StartError, without_verbatim};

fn open_writer(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .custom_flags(0x0200_0000 | 0x0020_0000)
        .open(path)
}

/// Opens `path` with no sharing, so Windows refuses to move the folder that holds it, as a scanner
/// does with a file just written.
fn hold(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .share_mode(0)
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

/// A program holds a save without sharing it, or locks its bytes: a hold shorter than the wait is
/// waited out and the start goes on, and one that stays ends with the person's next press. A backup
/// held the same way is refused with what Windows said. Each staying hold takes the whole second
/// of the wait.
#[test]
fn a_windows_held_save_is_changing_and_a_held_backup_is_not() {
    let lock: fn(&Path) -> io::Result<fs::File> = |path| {
        let file = fs::File::open(path)?;
        file.lock()?;
        Ok(file)
    };
    for (take, code) in [(hold as fn(&Path) -> io::Result<fs::File>, 32), (lock, 33)] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v1");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();

        let held = take(&drive.slot).unwrap();
        let start = Instant::now();
        let refused = store.before(&build, false);
        assert!(
            matches!(refused, Err(Error::Changed)),
            "{code}: {refused:?}"
        );
        assert!(start.elapsed() >= Duration::from_millis(900), "{code}");
        drop(held);
        drop(store.before(&build, false).unwrap());

        let held = take(&chosen.contents().join("saves/slot")).unwrap();
        let refused = store.restore(&chosen);
        assert!(
            matches!(&refused, Err(Error::File(error)) if error.raw_os_error() == Some(code)),
            "{code}: {refused:?}"
        );
        drop(held);
        store.restore(&chosen).unwrap();
        assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");

        let held = take(&drive.slot).unwrap();
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        let start = Instant::now();
        drop(store.before(&build, false).unwrap());
        assert!(start.elapsed() >= Duration::from_millis(250), "{code}");
        release.join().unwrap();
    }
}

/// The other process lets go after half a second, shorter than the wait's patience.
#[test]
fn a_windows_held_file_in_the_writing_folder_delays_a_backup_until_it_is_free() {
    let drive = Drive::new();
    let store = drive.store();
    let writing = store.base().join("writing");
    let holder = Rc::new(RefCell::new(None));
    let holding = Rc::clone(&holder);
    let start = Instant::now();
    let backup = during(
        move |step, path| {
            if step == Step::BeforeRename
                && path
                    .parent()
                    .is_some_and(|parent| parent.ends_with("backups"))
            {
                let file = hold(&writing.join("files/saves/slot"))?;
                *holding.borrow_mut() = Some(thread::spawn(move || {
                    thread::sleep(Duration::from_millis(500));
                    drop(file);
                }));
            }
            Ok(())
        },
        || store.backup(&Build::official("v1"), Kind::Manual),
    );
    if let Some(thread) = holder.borrow_mut().take() {
        thread.join().unwrap();
    }
    let backup = backup.unwrap().unwrap();
    assert!(start.elapsed() >= Duration::from_millis(500));
    assert_eq!(
        fs::read(backup.contents().join("saves/slot")).unwrap(),
        b"wanted"
    );
    assert_eq!(store.backups().unwrap(), [backup]);
}

#[test]
fn a_windows_folder_that_appears_during_a_backup_rename_is_left_alone() {
    let drive = Drive::new();
    let store = drive.store();
    let writing = store.base().join("writing");
    let source = writing.clone();
    let target = Rc::new(RefCell::new(None));
    let placed = Rc::clone(&target);
    let holder = Rc::new(RefCell::new(None));
    let holding = Rc::clone(&holder);
    let reached = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reached);
    let failure = during(
        move |step, path| {
            if step == Step::BeforeRename
                && path
                    .parent()
                    .is_some_and(|parent| parent.ends_with("backups"))
            {
                *placed.borrow_mut() = Some(path.to_owned());
                *holding.borrow_mut() = Some(hold(&source.join("files/saves/slot"))?);
            } else if step == Step::InUse && path == source.as_path() {
                let at = placed.borrow();
                let at = at.as_deref().expect("the backup rename was seen");
                fs::create_dir_all(at)?;
                fs::write(at.join("taken"), b"taken")?;
                drop(holding.borrow_mut().take());
                seen.set(true);
            }
            Ok(())
        },
        || store.backup(&Build::official("v1"), Kind::Manual),
    )
    .unwrap_err();
    assert!(reached.get());
    let Error::File(error) = failure else {
        panic!("the backup rename's refusal is lost: {failure:?}");
    };
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    let taken = target.borrow();
    let taken = taken.as_deref().expect("the backup rename was seen");
    assert_eq!(fs::read(taken.join("taken")).unwrap(), b"taken");
    let names = fs::read_dir(taken)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["taken"]);
    assert_eq!(
        fs::read(writing.join("files/saves/slot")).unwrap(),
        b"wanted"
    );
}

#[test]
fn a_windows_journal_file_that_appears_during_a_restore_rename_is_left_alone() {
    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v1");
    let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
    fs::write(&drive.slot, b"current").unwrap();
    let verified = Rc::new(RefCell::new(None::<PathBuf>));
    let record = Rc::new(RefCell::new(None::<PathBuf>));
    let from = Rc::clone(&record);
    let journal = Rc::new(RefCell::new(None::<PathBuf>));
    let to = Rc::clone(&journal);
    let holder = Rc::new(RefCell::new(None::<fs::File>));
    let holding = Rc::clone(&holder);
    let reached = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reached);
    let failure = during(
        move |step, path| {
            let name = path.file_name().and_then(|name| name.to_str());
            if step == Step::BeforeRename && name.is_some_and(|name| name.starts_with("verified-"))
            {
                *verified.borrow_mut() = Some(path.to_owned());
            } else if step == Step::BeforeRename
                && name.is_some_and(|name| name.starts_with("restored-"))
            {
                let source = verified
                    .borrow()
                    .as_deref()
                    .expect("the verified folder was renamed first")
                    .join("switch.json");
                *holding.borrow_mut() = Some(hold(&source)?);
                *from.borrow_mut() = Some(source);
                *to.borrow_mut() = Some(path.to_owned());
            } else if step == Step::InUse && from.borrow().as_deref() == Some(path) {
                let at = to.borrow();
                let at = at.as_deref().expect("the journal rename was seen");
                fs::write(at, b"taken")?;
                drop(holding.borrow_mut().take());
                seen.set(true);
            }
            Ok(())
        },
        || store.restore(&chosen),
    )
    .unwrap_err();
    assert!(reached.get());
    assert_eq!(failure.interrupted(), Some(Interrupted::Cleanup));
    let Some(Error::File(inner)) = failure.blocked_by() else {
        panic!("the journal rename's refusal is lost: {failure:?}");
    };
    assert_eq!(inner.kind(), io::ErrorKind::AlreadyExists);
    let taken = journal.borrow();
    let taken = taken.as_deref().expect("the journal rename was seen");
    assert_eq!(fs::read(taken).unwrap(), b"taken");
    assert!(record.borrow().as_deref().is_some_and(Path::is_file));
}

/// A drive whose data folder is `data_len` characters long, holding a game config and a save.
fn long_drive(data_len: usize) -> Drive {
    let folder = TempDir::with_prefix("long-saves-").unwrap();
    let base = without_verbatim(folder.path().canonicalize().unwrap());
    let root = long_root(&base, data_len);
    let game = root.join("game");
    fs::create_dir_all(&game).unwrap();
    fs::write(game.join(CONFIG_FILE), b"<Game/>").unwrap();
    fs::write(game.join("start.exe"), b"MZ").unwrap();
    let folders = Folders {
        config: root.join("config"),
        data: root.join("data"),
    };
    let store = open(&folders);
    let slot = store.title().join("saves/slot");
    fs::create_dir_all(slot.parent().unwrap()).unwrap();
    fs::write(&slot, b"wanted").unwrap();
    Drive {
        folders,
        slot,
        _root: folder,
    }
}

/// A backup and the restore of it take folders past 260 units on a data folder of 130
/// characters, while Windows opens no longer path, as delivered. A runner with long paths on
/// hides that, so the setting is turned off for a child process and put back after it.
#[test]
fn a_windows_backup_and_restore_below_a_longer_data_folder() {
    let child = "engine::saves::switch::tests::safety::windows::long_paths_backup_child";
    if let Some(passed) = child_without_long_paths(child) {
        assert!(
            passed,
            "long paths off: the backup and its restore still move"
        );
    }
}

#[test]
#[ignore = "started by the long path backup test with Windows' long paths off"]
fn long_paths_backup_child() {
    let drive = long_drive(130);
    let store = drive.store();
    let build = Build::official("v1");
    let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
    fs::write(&drive.slot, b"current").unwrap();
    store.restore(&chosen).unwrap();
    assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");
}
