use std::cell::Cell;
use std::fmt::Display;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::{Build, Drive, Interrupted, Kind, Step, during, stopped};
use crate::engine::saves::{Backup, Inventory, Saves};

struct Scene {
    drive: Drive,
    store: Saves,
    chosen: Backup,
    before: Vec<Backup>,
}

fn prepared() -> Scene {
    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v3");
    let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
    for bytes in ["two", "three", "four", "five"] {
        fs::write(&drive.slot, bytes).unwrap();
        store.backup(&build, Kind::Manual).unwrap().unwrap();
    }
    fs::write(&drive.slot, b"current").unwrap();
    let before = store.list().unwrap();
    Scene {
        drive,
        store,
        chosen,
        before,
    }
}

fn files_with(root: &Path, bytes: &[u8]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut todo = vec![root.to_owned()];
    while let Some(path) = todo.pop() {
        for entry in fs::read_dir(&path).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                todo.push(path);
            } else if fs::read(&path).unwrap() == bytes {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The folder that holds the person's live saves: the title while it is in place, or the `old`
/// folder of a restore that has moved it aside, and the installed set once that one is in place.
fn live_saves(title: &Path, base: &Path) -> Option<PathBuf> {
    let live = title.join("saves");
    if live.is_dir() {
        return Some(live);
    }
    for entry in fs::read_dir(base).ok()? {
        let moved = entry.ok()?.path().join("old/saves");
        if moved.is_dir() {
            return Some(moved);
        }
    }
    None
}

/// Whether the restore recorded its decision in the store: a switch is pending, is being cleaned
/// up, or already published a safety copy.
fn recorded(store: &Saves) -> bool {
    let named = fs::read_dir(store.base()).unwrap().any(|entry| {
        let name = entry.unwrap().file_name();
        let name = name.to_str().unwrap_or("");
        ["switch-", "verified-", "restored-", "rolled-back-"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
    });
    named
        || store
            .backups()
            .unwrap()
            .iter()
            .any(|row| row.kind == Kind::Safety)
}

fn assert_backups(
    reopened: &Saves,
    inventory: &Inventory,
    chosen: &Backup,
    at: impl Display,
    kept: usize,
) {
    assert!(
        inventory.backups.len() >= kept,
        "at {at}: {} backups are left, {kept} were there before",
        inventory.backups.len()
    );
    assert!(
        inventory.backups.contains(chosen),
        "at {at}: the backup restored from is gone"
    );
    for row in &inventory.backups {
        row.verify(&reopened.disk).unwrap();
    }
}

fn assert_next_start(drive: &Drive, chosen: &Backup, before: &[Backup]) {
    let reopened = drive.store();
    reopened.check().unwrap();
    let inventory = reopened.inspect().unwrap();
    assert_eq!(inventory.recovery, None, "the next start settled");
    assert_backups(
        &reopened,
        &inventory,
        chosen,
        "the next start",
        before.len(),
    );
    assert!(drive.slot.is_file(), "the live save folder is missing");
    reopened.check().unwrap();
}

fn refusing(trash: PathBuf) -> impl FnMut(Step, &Path) -> io::Result<()> + 'static {
    move |step, path| {
        if step == Step::Unlink && path.starts_with(&trash) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

struct RetiredScene {
    drive: Drive,
    store: Saves,
    chosen: Backup,
    before: Vec<Backup>,
    trash: PathBuf,
}

fn retired_scene() -> RetiredScene {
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
    during(refusing(trash.clone()), || {
        store.backup(&build, Kind::Manual)
    })
    .unwrap()
    .unwrap();
    assert!(trash.is_dir(), "the oldest backup stays in retired");
    let before = store.backups().unwrap();
    let chosen = before[2].clone();
    fs::write(&drive.slot, b"current").unwrap();
    RetiredScene {
        drive,
        store,
        chosen,
        before,
        trash,
    }
}

fn assert_kept(
    reopened: &Saves,
    inventory: &Inventory,
    before: &[Backup],
    chosen: &Backup,
    at: impl Display,
) {
    assert_backups(reopened, inventory, chosen, &at, before.len());
    for row in before {
        assert!(
            inventory.backups.contains(row),
            "at {at}: an earlier backup is gone"
        );
    }
}

/// A restore stopped at any step, with a cloud program writing one save into the live folder before
/// the next start, making the folder again where the restore moved it away, goes on at that start.
/// Takes over a second: the restore is repeated once for each of its steps.
#[test]
fn a_stopped_restore_goes_on_past_a_save_a_cloud_program_wrote_into_the_live_folder() {
    let mut stopped_at = 0;
    let mut completed = false;
    for k in 1..=200 {
        let Scene {
            drive,
            store,
            chosen,
            before,
        } = prepared();
        let live = store.title().join("saves");
        let Some(result) = stopped(k, |_, _| Ok(()), || store.restore(&chosen)) else {
            fs::create_dir_all(&live).unwrap();
            fs::write(live.join("cloud"), b"cloud").unwrap();
            drop(store);
            assert_next_start(&drive, &chosen, &before);
            let copies = files_with(&drive.folders.data, b"cloud");
            assert_eq!(copies.len(), 1, "step {k}: {copies:?}");
            stopped_at += 1;
            continue;
        };
        result.unwrap();
        completed = true;
        break;
    }
    assert!(
        completed && stopped_at > 20,
        "the restore had only {stopped_at} steps to stop at"
    );
}

/// A cloud program writing one save into the live folder at every step of a restore that runs on,
/// making the folder again where the restore moved it away, leaves the next start able to go on,
/// the file somewhere findable, and every earlier backup. Takes over a second: the restore is
/// repeated once for each of its steps.
#[test]
fn a_restore_running_on_keeps_a_save_a_cloud_program_writes_into_the_live_folder() {
    let mut written_at = 0;
    let mut completed = false;
    for k in 1..=200 {
        let Scene {
            drive,
            store,
            chosen,
            before,
        } = prepared();
        let live = store.title().join("saves");
        let steps = Rc::new(Cell::new(0_usize));
        let wrote = Rc::new(Cell::new(false));
        let seen_steps = Rc::clone(&steps);
        let seen_wrote = Rc::clone(&wrote);
        let action = move |_: Step, _: &Path| -> io::Result<()> {
            let next = seen_steps.get() + 1;
            seen_steps.set(next);
            if next == k {
                fs::create_dir_all(&live)?;
                fs::write(live.join("cloud"), b"cloud")?;
                seen_wrote.set(true);
            }
            Ok(())
        };
        let result = stopped(usize::MAX, action, || store.restore(&chosen)).unwrap();
        if steps.get() < k {
            result.unwrap();
            completed = true;
            break;
        }
        assert!(wrote.get(), "step {k}");
        drop(store);
        assert_next_start(&drive, &chosen, &before);
        let copies = files_with(&drive.folders.data, b"cloud");
        assert_eq!(copies.len(), 1, "step {k}: {copies:?}");
        written_at += 1;
    }
    assert!(
        completed && written_at > 20,
        "the restore had only {written_at} steps to write at"
    );
}

/// A file that comes into the replaced saves held in `finished/new` at the read of those saves
/// during a rollback keeps the next start able to go on, stays in `set-aside/`, and leaves the
/// previous saves back in place with every backup untouched.
#[test]
fn a_file_that_comes_into_the_replaced_saves_during_a_rollback_stays_beside_the_store() {
    let Scene {
        drive,
        store,
        chosen,
        before,
    } = prepared();
    let reached = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reached);
    let failure = during(
        move |step, path| {
            if step == Step::BeforeRename
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("verified-"))
            {
                return Err(io::ErrorKind::StorageFull.into());
            }
            if step == Step::Read
                && path.ends_with("finished/new/saves/slot")
                && !seen.replace(true)
            {
                fs::write(path.with_file_name("cloud"), b"cloud")?;
            }
            Ok(())
        },
        || store.restore(&chosen),
    )
    .unwrap_err();
    assert!(reached.get(), "the rollback never read the replaced saves");
    assert_eq!(failure.interrupted(), Some(Interrupted::RolledBack));
    drop(store);
    assert_next_start(&drive, &chosen, &before);
    assert_eq!(fs::read(&drive.slot).unwrap(), b"current");
    let reopened = drive.store();
    let folded = fs::read_dir(reopened.base().join("set-aside"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    let [aside] = folded.as_slice() else {
        panic!("expected one set-aside folder: {folded:?}");
    };
    assert!(
        aside
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("new-"),
        "{aside:?}"
    );
    assert_eq!(fs::read(aside.join("saves/cloud")).unwrap(), b"cloud");
}

/// A restore stopped at any step after a file came just before the live folder was moved to `old`
/// goes on at the next start. Takes over a second: the restore is repeated once for each of its
/// steps.
#[test]
fn a_restore_stopped_after_a_file_came_into_the_live_folder_before_it_moved_to_old_goes_on() {
    let mut stopped_at = 0;
    let mut completed = false;
    for k in 1..=200 {
        let Scene {
            drive,
            store,
            chosen,
            before,
        } = prepared();
        let live = store.title().join("saves");
        let written = Rc::new(Cell::new(false));
        let arrived = Rc::clone(&written);
        let action = move |step: Step, path: &Path| -> io::Result<()> {
            if step == Step::BeforeRename && path.ends_with("old") && !arrived.replace(true) {
                fs::write(live.join("arrived"), b"arrived")?;
            }
            Ok(())
        };
        let Some(result) = stopped(k, action, || store.restore(&chosen)) else {
            let written_now = written.get();
            drop(store);
            assert_next_start(&drive, &chosen, &before);
            let copies = files_with(&drive.folders.data, b"arrived");
            if written_now {
                assert_eq!(copies.len(), 1, "step {k}: {copies:?}");
            } else {
                assert_eq!(copies.len(), 0, "step {k}: {copies:?}");
            }
            stopped_at += 1;
            continue;
        };
        result.unwrap();
        assert!(written.get(), "the move to old was never reached");
        drop(store);
        assert_next_start(&drive, &chosen, &before);
        let copies = files_with(&drive.folders.data, b"arrived");
        assert_eq!(copies.len(), 1, "the finished restore: {copies:?}");
        completed = true;
        break;
    }
    assert!(
        completed && stopped_at > 20,
        "the restore had only {stopped_at} steps to stop at"
    );
}

/// A restore stopped at any step keeps a save that a cloud program wrote into the live folder, and
/// a change made to the live saves the restore had moved aside keeps the original saves and their
/// safety copy beside the store. Takes over a second: the restore is repeated once for each of its
/// steps.
#[test]
fn a_restore_stopped_at_any_step_keeps_the_foreign_save_and_the_original_saves() {
    let mut stopped_at = 0;
    let mut completed = false;
    for k in 1..=200 {
        let Scene {
            drive,
            store,
            chosen,
            before,
        } = prepared();
        let title = store.title();
        let base = store.base();
        let Some(result) = stopped(k, |_, _| Ok(()), || store.restore(&chosen)) else {
            let live = live_saves(&title, &base).expect("the live saves are on the disk");
            fs::write(live.join("cloud"), b"cloud").unwrap();
            drop(store);
            assert_next_start(&drive, &chosen, &before);
            let copies = files_with(&drive.folders.data, b"cloud");
            assert_eq!(copies.len(), 1, "step {k}: {copies:?}");
            stopped_at += 1;
            continue;
        };
        result.unwrap();
        completed = true;
        break;
    }
    assert!(
        completed && stopped_at > 20,
        "the restore had only {stopped_at} steps to stop at"
    );

    let mut changed_at = 0;
    let mut completed = false;
    for k in 1..=200 {
        let Scene {
            drive,
            store,
            chosen,
            before,
        } = prepared();
        let title = store.title();
        let base = store.base();
        let Some(result) = stopped(k, |_, _| Ok(()), || store.restore(&chosen)) else {
            if !recorded(&store) {
                continue;
            }
            let live = live_saves(&title, &base).expect("the live saves are on the disk");
            fs::write(live.join("slot"), b"changed").unwrap();
            drop(store);
            assert_next_start(&drive, &chosen, &before);
            let changed = files_with(&drive.folders.data, b"changed");
            assert_eq!(changed.len(), 1, "step {k}: {changed:?}");
            let current = files_with(&drive.folders.data, b"current");
            assert_eq!(current.len(), 1, "step {k}: {current:?}");
            changed_at += 1;
            continue;
        };
        result.unwrap();
        completed = true;
        break;
    }
    assert!(
        completed && changed_at > 20,
        "the restore was recorded for only {changed_at} of its steps"
    );
}

/// A restore with a backup whose clearing is refused in `retired` goes on at every step, both while
/// the folder is still refused and once it is writable again. Takes over a second: the restore is
/// repeated once for each of its steps.
#[test]
fn a_restore_with_a_refused_retired_clearing_goes_on_at_every_step() {
    let mut stopped_at = 0;
    let mut completed = false;
    for k in 1..=200 {
        let RetiredScene {
            drive,
            store,
            chosen,
            before,
            trash,
        } = retired_scene();
        let Some(result) = stopped(k, refusing(trash.clone()), || store.restore(&chosen)) else {
            drop(store);
            let reopened = drive.store();
            let inventory = during(refusing(trash.clone()), || {
                reopened.check().unwrap();
                reopened.inspect().unwrap()
            });
            assert_eq!(inventory.recovery, None, "step {k}");
            assert!(trash.is_dir(), "step {k}: retired stays occupied");
            assert!(drive.slot.is_file(), "step {k}: the live saves are missing");
            assert_kept(&reopened, &inventory, &before, &chosen, k);
            drop(reopened);
            let reopened = drive.store();
            reopened.check().unwrap();
            let inventory = reopened.inspect().unwrap();
            assert!(
                !trash.exists(),
                "step {k}: retired is cleared once writable"
            );
            assert_kept(&reopened, &inventory, &before, &chosen, k);
            stopped_at += 1;
            continue;
        };
        result.unwrap();
        completed = true;
        break;
    }
    assert!(
        completed && stopped_at > 20,
        "the restore had only {stopped_at} steps to stop at"
    );

    let RetiredScene {
        drive,
        store,
        chosen,
        before,
        trash,
    } = retired_scene();
    let refused = trash.clone();
    let failure = during(
        move |step, path| {
            if step == Step::Unlink && path.starts_with(&refused) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let commits = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("verified-"));
            if step == Step::BeforeRename && commits {
                return Err(io::ErrorKind::StorageFull.into());
            }
            Ok(())
        },
        || store.restore(&chosen),
    )
    .unwrap_err();
    assert_eq!(failure.interrupted(), Some(Interrupted::RolledBack));
    drop(store);
    let reopened = drive.store();
    let inventory = during(refusing(trash.clone()), || {
        reopened.check().unwrap();
        reopened.inspect().unwrap()
    });
    assert_eq!(inventory.recovery, None);
    assert!(trash.is_dir());
    assert!(drive.slot.is_file());
    assert_kept(
        &reopened,
        &inventory,
        &before,
        &chosen,
        "the failed install",
    );
    drop(reopened);
    let reopened = drive.store();
    reopened.check().unwrap();
    let inventory = reopened.inspect().unwrap();
    assert!(!trash.exists());
    assert_kept(
        &reopened,
        &inventory,
        &before,
        &chosen,
        "the failed install",
    );
}
