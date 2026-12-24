use std::cell::Cell;
use std::fs;
use std::io;
use std::path::Path;
use std::rc::Rc;

use super::{Build, Drive, Error, Interrupted, Kind, Step, during, receipts};
use crate::engine::saves::Recovery;

fn publication(step: Step, path: &Path) -> io::Result<()> {
    if step == Step::BeforeRename && path.parent().unwrap().ends_with("backups") {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

#[test]
fn a_committed_cleanup_failure_stays_distinct_until_the_last_removal() {
    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v2");
    let selected = store.backup(&build, Kind::Manual).unwrap().unwrap();
    fs::write(&drive.slot, b"current").unwrap();
    let fault = |step, path: &Path| {
        if step == Step::Unlink && path.ends_with("old/saves/slot") {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    };
    let error = during(fault, || store.restore(&selected)).unwrap_err();
    assert_eq!(error.interrupted(), Some(Interrupted::Cleanup));
    drop(store);
    for _ in 0..2 {
        let reopened = drive.store();
        during(fault, || {
            for error in [
                reopened.inspect().unwrap_err(),
                reopened.check().unwrap_err(),
                reopened.before(&build, true).unwrap_err(),
                reopened.backup(&build, Kind::Manual).unwrap_err(),
            ] {
                assert_eq!(error.interrupted(), Some(Interrupted::Cleanup));
            }
        });
        assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");
        let old = fs::read_dir(reopened.base())
            .unwrap()
            .map(|entry| entry.unwrap().path().join("old/saves/slot"))
            .find(|path| path.is_file())
            .unwrap();
        assert_eq!(fs::read(old).unwrap(), b"current");
        assert!(!reopened.played().try_exists().unwrap());
    }
    let reopened = drive.store();
    assert_eq!(
        reopened.inspect().unwrap().recovery,
        Some(Recovery::Restored)
    );
    assert_eq!(reopened.inspect().unwrap().recovery, None);
    assert_eq!(
        receipts(&reopened),
        [
            (Kind::Safety, b"current".to_vec()),
            (Kind::Manual, b"wanted".to_vec()),
        ]
    );
}

fn last_directory(step: Step, path: &Path) -> io::Result<()> {
    if step == Step::Unlink && path.ends_with("finished") {
        assert_eq!(fs::read_dir(path).unwrap().count(), 0);
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn committing(step: Step, path: &Path) -> bool {
    step == Step::BeforeRename
        && path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("verified-")
}

fn cleanup_journal(base: &Path, rollback: bool) -> std::path::PathBuf {
    let prefix = if rollback {
        "rolled-back-"
    } else {
        "restored-"
    };
    let paths: Vec<_> = fs::read_dir(base)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .collect();
    let [path] = paths.as_slice() else {
        panic!("expected exactly one live journal: {paths:?}");
    };
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with(prefix));
    assert_eq!(path.extension().unwrap(), "json");
    path.clone()
}

#[test]
fn the_last_directory_cannot_erase_the_restore_or_rollback_decision() {
    for (commit, absent) in [(true, false), (false, false), (true, true), (false, true)] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v3");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
        if absent {
            fs::remove_dir_all(store.root()).unwrap();
        } else {
            fs::write(&drive.slot, b"previous").unwrap();
        }
        let (pending, recovered) = if commit {
            (Interrupted::Cleanup, Recovery::Restored)
        } else {
            (Interrupted::RolledBack, Recovery::RolledBack)
        };
        let reached = Rc::new(Cell::new(false));
        let seen = Rc::clone(&reached);
        let failure = during(
            move |step, path| {
                if !commit && committing(step, path) {
                    return Err(io::ErrorKind::StorageFull.into());
                }
                last_directory(step, path).inspect_err(|_| seen.set(true))
            },
            || store.restore(&chosen),
        );
        assert!(reached.get());
        assert_eq!(failure.unwrap_err().interrupted(), Some(pending));
        let journal = cleanup_journal(&store.base(), !commit);
        let evidence = fs::read(&journal).unwrap();
        let expected = store.backups().unwrap();
        drop(store);
        for _ in 0..2 {
            let reopened = drive.store();
            let attempts = Rc::new(Cell::new(0));
            let seen = Rc::clone(&attempts);
            during(
                move |step, path| {
                    last_directory(step, path).inspect_err(|_| seen.set(seen.get() + 1))
                },
                || {
                    for error in [
                        reopened.inspect().unwrap_err(),
                        reopened.check().unwrap_err(),
                        reopened.before(&build, false).unwrap_err(),
                        reopened.backup(&build, Kind::Manual).unwrap_err(),
                        reopened.restore(&chosen).unwrap_err(),
                        reopened.separate().unwrap_err(),
                    ] {
                        assert_eq!(error.interrupted(), Some(pending));
                    }
                },
            );
            assert_eq!(attempts.get(), 6);
            assert_eq!(fs::read(&journal).unwrap(), evidence);
            let rows = reopened.backups().unwrap();
            assert_eq!(rows, expected);
            if commit && !absent {
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].kind, Kind::Safety);
                rows[0].verify(&reopened.disk).unwrap();
                assert_eq!(
                    fs::read(rows[0].contents().join("saves/slot")).unwrap(),
                    b"previous"
                );
            } else {
                assert_eq!(rows, std::slice::from_ref(&chosen));
            }
            assert_eq!(rows.last(), Some(&chosen));
            assert_eq!(
                fs::read(chosen.contents().join("saves/slot")).unwrap(),
                b"wanted"
            );
            assert!(!reopened.played().try_exists().unwrap());
            if commit {
                assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");
            } else if absent {
                assert!(!reopened.root().try_exists().unwrap());
            } else {
                assert_eq!(fs::read(&drive.slot).unwrap(), b"previous");
            }
        }
        let reopened = drive.store();
        assert_eq!(reopened.inspect().unwrap().recovery, Some(recovered));
        assert_eq!(reopened.inspect().unwrap().recovery, None);
        assert!(!journal.try_exists().unwrap());
        assert_eq!(reopened.list().unwrap(), expected);
        assert_eq!(
            reopened.backup(&build, Kind::Manual).unwrap().is_some(),
            commit || !absent
        );
    }
}

#[test]
fn a_changed_cleanup_record_cannot_authorize_another_write() {
    for rollback in [false, true] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v3");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
        fs::write(&drive.slot, b"previous").unwrap();
        let reached = Rc::new(Cell::new(false));
        let seen = Rc::clone(&reached);
        let pending = if rollback {
            "finished/new/saves/slot"
        } else {
            "finished/old/saves/slot"
        };
        let failure = during(
            move |step, path| {
                if rollback && committing(step, path) {
                    return Err(io::ErrorKind::StorageFull.into());
                }
                if step == Step::Unlink && path.ends_with(pending) {
                    seen.set(true);
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                Ok(())
            },
            || store.restore(&chosen),
        );
        assert!(reached.get());
        let decision = if rollback {
            Interrupted::RolledBack
        } else {
            Interrupted::Cleanup
        };
        assert_eq!(failure.unwrap_err().interrupted(), Some(decision));
        let base = store.base();
        let journal = cleanup_journal(&base, rollback);
        let mut changed = fs::read(&journal).unwrap();
        changed.push(b' ');
        fs::write(&journal, &changed).unwrap();
        let before = store.backups().unwrap();
        drop(store);
        for _ in 0..2 {
            let reopened = drive.store();
            assert!(matches!(reopened.check(), Err(Error::Recovery)));
            assert!(matches!(
                reopened.before(&build, true),
                Err(Error::Recovery)
            ));
            assert!(matches!(reopened.inspect(), Err(Error::Recovery)));
            assert!(matches!(
                reopened.backup(&build, Kind::Manual),
                Err(Error::Recovery)
            ));
            assert!(matches!(reopened.restore(&chosen), Err(Error::Recovery)));
            assert!(matches!(reopened.separate(), Err(Error::Recovery)));
            assert_eq!(fs::read(&journal).unwrap(), changed);
            assert_eq!(reopened.backups().unwrap(), before);
            assert!(!reopened.played().try_exists().unwrap());
            for backup in &before {
                backup.verify(&reopened.disk).unwrap();
            }
            let held = if rollback { "wanted" } else { "previous" };
            assert_eq!(fs::read(base.join(pending)).unwrap(), held.as_bytes());
            let active = if rollback { "previous" } else { "wanted" };
            assert_eq!(fs::read(&drive.slot).unwrap(), active.as_bytes());
        }
    }
}

#[test]
fn each_interrupted_rollback_rename_and_removal_restores_the_same_state_twice() {
    for absent in [false, true] {
        for (step, suffix) in [
            (Step::Renamed, "new"),
            (Step::Renamed, "00000000"),
            (Step::Renamed, "journal"),
            (Step::Renamed, "finished"),
            (Step::Removed, "saves/slot"),
            (Step::Removed, "new"),
            (Step::Removed, "safety"),
            (Step::Removed, "finished"),
            (Step::Removed, "journal"),
        ] {
            if absent && matches!(suffix, "00000000" | "safety") {
                continue;
            }
            let drive = Drive::new();
            let store = drive.store();
            let build = Build::official("v3");
            let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
            if absent {
                fs::remove_dir_all(store.root()).unwrap();
            } else {
                fs::write(&drive.slot, b"old").unwrap();
            }
            let reached = Rc::new(Cell::new(false));
            let seen = Rc::clone(&reached);
            let mut rolling_back = false;
            let result = during(
                move |event, path| {
                    if committing(event, path) {
                        rolling_back = true;
                        return Err(io::ErrorKind::StorageFull.into());
                    }
                    if rolling_back && event == step {
                        let hit = if suffix == "journal" {
                            path.file_name()
                                .unwrap()
                                .to_str()
                                .unwrap()
                                .starts_with("rolled-back-")
                        } else {
                            path.ends_with(suffix)
                        };
                        if hit {
                            seen.set(true);
                            return Err(io::ErrorKind::Interrupted.into());
                        }
                    }
                    Ok(())
                },
                || store.restore(&chosen),
            );
            assert!(reached.get(), "{absent} {step:?} {suffix}");
            let error = result.unwrap_err();
            if matches!(suffix, "new" | "00000000") && step == Step::Renamed {
                assert!(matches!(error, Error::Recovery));
            } else {
                assert_eq!(error.interrupted(), Some(Interrupted::RolledBack));
            }
            drop(store);
            for pass in 0..2 {
                let reopened = drive.store();
                let recovered = reopened.inspect().unwrap();
                let interrupted = pass == 0 && (step, suffix) != (Step::Removed, "journal");
                assert_eq!(
                    recovered.recovery,
                    interrupted.then_some(Recovery::RolledBack)
                );
                assert_eq!(recovered.backups, std::slice::from_ref(&chosen));
                assert_eq!(
                    fs::read(chosen.contents().join("saves/slot")).unwrap(),
                    b"wanted"
                );
                if absent {
                    assert!(!reopened.root().try_exists().unwrap());
                } else {
                    assert_eq!(fs::read(&drive.slot).unwrap(), b"old");
                }
                assert!(!reopened.played().try_exists().unwrap());
            }
        }
    }
}

#[test]
fn an_incomplete_sixth_receipt_cannot_retire_a_verified_backup() {
    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v3");
    for bytes in ["first", "two", "three", "four", "five"] {
        fs::write(&drive.slot, bytes).unwrap();
        store.backup(&build, Kind::Manual).unwrap().unwrap();
    }
    let before = store.list().unwrap();
    fs::write(&drive.slot, b"six").unwrap();
    let result = during(
        |step, path| {
            if step == Step::Renamed && path.parent().unwrap().ends_with("backups") {
                fs::write(path.join("files/saves/slot"), b"bad").unwrap();
            }
            Ok(())
        },
        || store.backup(&build, Kind::Manual),
    );
    assert!(matches!(result, Err(Error::Integrity)));
    let published = store.backups().unwrap();
    assert_eq!(published[1..], before);
    let damaged = published[0].contents().join("saves/slot");
    assert_eq!(fs::read(&damaged).unwrap(), b"bad");
    drop(store);
    for _ in 0..2 {
        let reopened = drive.store();
        reopened.check().unwrap();
        assert_eq!(reopened.inspect().unwrap().backups, published);
        for row in &before {
            row.verify(&reopened.disk).unwrap();
        }
        assert_eq!(fs::read(&drive.slot).unwrap(), b"six");
    }
    fs::write(&drive.slot, b"seven").unwrap();
    let store = drive.store();
    let next = store.backup(&build, Kind::Manual).unwrap().unwrap();
    let rows = store.list().unwrap();
    assert_eq!(rows[0], next);
    assert_eq!(rows[1..], before[..4]);
    let name = damaged.strip_prefix(store.base().join("backups")).unwrap();
    let aside = store.base().join("set-aside").join(name);
    assert_eq!(fs::read(aside).unwrap(), b"bad");
}

/// A file that comes into the oldest backup between its check and the move that retires it stays:
/// the backup is checked again in `retired`, moved whole into `set-aside/`, the five newest sound
/// backups are untouched, and a stop between the move and its removal ends the same way at the
/// next start.
#[test]
fn a_file_that_comes_into_the_oldest_backup_between_its_check_and_its_removal_stays() {
    for stop in [false, true] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v3");
        for bytes in ["first", "two", "three", "four", "five"] {
            fs::write(&drive.slot, bytes).unwrap();
            store.backup(&build, Kind::Manual).unwrap().unwrap();
        }
        let before = store.list().unwrap();
        let oldest = before.last().unwrap().clone();
        let oldest_folder = oldest.contents().parent().unwrap().to_owned();
        let name = oldest_folder
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        fs::write(&drive.slot, b"six").unwrap();
        let reached = Rc::new(Cell::new(false));
        let seen = Rc::clone(&reached);
        let source = oldest_folder;
        let result = during(
            move |step, path| {
                if !path.ends_with("retired") {
                    return Ok(());
                }
                if stop && step == Step::Renamed && !seen.replace(true) {
                    fs::write(path.join("files/saves/new"), b"mine")?;
                    return Err(io::ErrorKind::Interrupted.into());
                }
                if !stop && step == Step::BeforeRename && !seen.replace(true) {
                    fs::write(source.join("files/saves/new"), b"mine")?;
                }
                Ok(())
            },
            || store.backup(&build, Kind::Manual),
        );
        assert!(reached.get(), "stop={stop}: the hook did not fire");
        if stop {
            result.unwrap_err();
        } else {
            result.unwrap().unwrap();
        }
        drop(store);
        for pass in 0..2 {
            let reopened = drive.store();
            let inventory = reopened.inspect().unwrap();
            assert_eq!(inventory.backups.len(), 5, "stop={stop} pass={pass}");
            assert_eq!(
                inventory.backups[1..],
                before[..4],
                "stop={stop} pass={pass}"
            );
            for row in &before[..4] {
                row.verify(&reopened.disk).unwrap();
            }
            let six = &inventory.backups[0];
            assert_eq!(
                fs::read(six.contents().join("saves/slot")).unwrap(),
                b"six",
                "stop={stop} pass={pass}"
            );
            six.verify(&reopened.disk).unwrap();
            let aside = reopened.base().join("set-aside").join(&name);
            assert_eq!(
                fs::read(aside.join("files/saves/new")).unwrap(),
                b"mine",
                "stop={stop} pass={pass}"
            );
            assert_eq!(
                fs::read(aside.join("files/saves/slot")).unwrap(),
                b"first",
                "stop={stop} pass={pass}"
            );
            assert!(aside.join("record.json").is_file());
            assert!(!reopened.base().join("retired").exists());
        }
    }
}

/// A file that comes into the oldest backup at its root between its check and its removal stays
/// with the whole backup: the backup differs from its record and moves whole into `set-aside/`.
#[test]
fn a_file_that_comes_into_the_oldest_backups_root_stays_with_the_whole_backup() {
    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v3");
    for bytes in ["first", "two", "three", "four", "five"] {
        fs::write(&drive.slot, bytes).unwrap();
        store.backup(&build, Kind::Manual).unwrap().unwrap();
    }
    let before = store.list().unwrap();
    let oldest = before.last().unwrap().clone();
    let oldest_folder = oldest.contents().parent().unwrap().to_owned();
    let name = oldest_folder
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    fs::write(&drive.slot, b"six").unwrap();
    let reached = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reached);
    let source = oldest_folder;
    let result = during(
        move |step, path| {
            if step == Step::BeforeRename && path.ends_with("retired") && !seen.replace(true) {
                fs::write(source.join("new"), b"mine")?;
            }
            Ok(())
        },
        || store.backup(&build, Kind::Manual),
    );
    assert!(reached.get(), "the hook did not fire");
    result.unwrap().unwrap();
    drop(store);
    let reopened = drive.store();
    let inventory = reopened.inspect().unwrap();
    assert_eq!(inventory.backups.len(), 5);
    assert_eq!(inventory.backups[1..], before[..4]);
    for row in &inventory.backups {
        row.verify(&reopened.disk).unwrap();
    }
    let aside = reopened.base().join("set-aside").join(&name);
    assert_eq!(fs::read(aside.join("new")).unwrap(), b"mine");
    assert_eq!(fs::read(aside.join("files/saves/slot")).unwrap(), b"first");
    assert!(aside.join("record.json").is_file());
    assert!(!reopened.base().join("retired").exists());
}

/// A backup whose clearing is refused stays in `retired`, and neither that refusal nor the next
/// backup fails: the oldest backup waits in the list while `retired` is occupied, and once the
/// refusal is gone the next look clears `retired` and the next rotation goes on.
#[test]
fn a_backup_whose_clearing_is_refused_never_makes_the_next_backup_fail() {
    for refusal in ["unlink", "set-aside"] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v3");
        for bytes in ["first", "two", "three", "four", "five"] {
            fs::write(&drive.slot, bytes).unwrap();
            store.backup(&build, Kind::Manual).unwrap().unwrap();
        }
        let before = store.list().unwrap();
        let oldest = before.last().unwrap().clone();
        let source = oldest.contents().parent().unwrap().to_owned();
        let name = source.file_name().unwrap().to_str().unwrap().to_owned();
        let base = store.base();
        let trash = base.join("retired");
        if refusal == "set-aside" {
            fs::write(base.join("set-aside"), b"a file").unwrap();
        }
        fs::write(&drive.slot, b"six").unwrap();
        let reached = Rc::new(Cell::new(false));
        let seen = Rc::clone(&reached);
        let first_refusal = trash.clone();
        let result = during(
            move |step, path| match refusal {
                "unlink" => {
                    if step == Step::Unlink && path.starts_with(&first_refusal) {
                        seen.set(true);
                        return Err(io::ErrorKind::PermissionDenied.into());
                    }
                    Ok(())
                }
                _ => {
                    if step == Step::BeforeRename && path == first_refusal && !seen.replace(true) {
                        fs::write(source.join("files/saves/new"), b"mine")?;
                    }
                    Ok(())
                }
            },
            || store.backup(&build, Kind::Manual),
        );
        assert!(reached.get(), "{refusal}: the hook did not fire");
        let six = result
            .unwrap_or_else(|error| panic!("{refusal}: {error:?}"))
            .unwrap();
        // Every look clears `retired`, so the refusal stands during this one too.
        let refused_list = || {
            let list_refused = trash.clone();
            during(
                move |step, path| {
                    if refusal == "unlink"
                        && step == Step::Unlink
                        && path.starts_with(&list_refused)
                    {
                        return Err(io::ErrorKind::PermissionDenied.into());
                    }
                    Ok(())
                },
                || store.list(),
            )
            .unwrap()
        };
        let rows = refused_list();
        assert_eq!(rows.len(), 5, "{refusal}");
        assert_eq!(rows[0], six, "{refusal}");
        assert_eq!(rows[1..], before[..4], "{refusal}");
        assert!(trash.is_dir(), "{refusal}: retired stays occupied");
        assert!(trash.join("record.json").is_file(), "{refusal}");
        if refusal == "set-aside" {
            assert_eq!(
                fs::read(trash.join("files/saves/new")).unwrap(),
                b"mine",
                "{refusal}"
            );
        }

        // While `retired` is still occupied, the next backup lands and the oldest stays.
        fs::write(&drive.slot, b"seven").unwrap();
        let still_refused = trash.clone();
        let result = during(
            move |step, path| {
                if refusal == "unlink" && step == Step::Unlink && path.starts_with(&still_refused) {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                Ok(())
            },
            || store.backup(&build, Kind::Manual),
        );
        let seven = result
            .unwrap_or_else(|error| panic!("{refusal}: the next backup: {error:?}"))
            .unwrap();
        let rows = refused_list();
        assert_eq!(
            rows,
            vec![
                seven.clone(),
                six.clone(),
                before[0].clone(),
                before[1].clone(),
                before[2].clone(),
                before[3].clone()
            ],
            "{refusal}"
        );
        assert!(trash.is_dir(), "{refusal}: retired still occupied");

        if refusal == "set-aside" {
            fs::remove_file(base.join("set-aside")).unwrap();
        }
        drop(store);
        let reopened = drive.store();
        reopened.check().unwrap();
        assert!(!trash.exists(), "{refusal}: the next look cleared retired");
        if refusal == "set-aside" {
            let aside = base.join("set-aside").join(&name);
            assert_eq!(fs::read(aside.join("files/saves/new")).unwrap(), b"mine");
            assert_eq!(fs::read(aside.join("files/saves/slot")).unwrap(), b"first");
            assert!(aside.join("record.json").is_file());
        }
        assert_eq!(reopened.list().unwrap().len(), 6, "{refusal}");

        // The next backup rotates the two oldest now that `retired` is free.
        fs::write(&drive.slot, b"eight").unwrap();
        let eight = reopened.backup(&build, Kind::Manual).unwrap().unwrap();
        let rows = reopened.list().unwrap();
        assert_eq!(
            rows,
            vec![eight, seven, six, before[0].clone(), before[1].clone(),],
            "{refusal}"
        );
    }
}

/// A file that comes into the saves a restore replaces between their check and their removal
/// stays: what was replaced is checked again under its new name, moved whole beside the store into
/// `set-aside/`, the restored set and the sound backups are untouched, and a stop between that
/// check and the removal ends the same way at the next start.
#[test]
fn a_file_that_comes_into_the_saves_a_restore_replaces_stays_beside_the_store() {
    for (when, stop) in [
        ("before-check", false),
        ("during-removal", false),
        ("stop", true),
    ] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v3");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
        for bytes in ["two", "three", "four", "five"] {
            fs::write(&drive.slot, bytes).unwrap();
            store.backup(&build, Kind::Manual).unwrap().unwrap();
        }
        let before = store.list().unwrap();
        assert_eq!(before.len(), 5);
        fs::write(&drive.slot, b"current").unwrap();
        let title = store.title();
        let reached = Rc::new(Cell::new(false));
        let seen = Rc::clone(&reached);
        let result = during(
            move |step, path| {
                match when {
                    "before-check" => {
                        if step == Step::BeforeRename
                            && path.ends_with("old")
                            && !seen.replace(true)
                        {
                            fs::write(title.join("saves/new"), b"mine")?;
                        }
                    }
                    _ => {
                        if step == Step::Unlink
                            && path.ends_with("old/saves/slot")
                            && !seen.replace(true)
                        {
                            fs::write(path.with_file_name("new"), b"mine")?;
                            if stop {
                                return Err(io::ErrorKind::Interrupted.into());
                            }
                        }
                    }
                }
                Ok(())
            },
            || store.restore(&chosen),
        );
        assert!(reached.get(), "{when}: the hook did not fire");
        let digest = if stop {
            let error = result.unwrap_err();
            assert_eq!(error.interrupted(), Some(Interrupted::Cleanup), "{when}");
            let journal = cleanup_journal(&store.base(), false);
            let name = journal.file_name().unwrap().to_str().unwrap();
            Some(
                name.strip_prefix("restored-")
                    .and_then(|name| name.strip_suffix(".json"))
                    .unwrap()
                    .to_owned(),
            )
        } else {
            result.unwrap();
            None
        };
        drop(store);
        for pass in 0..2 {
            let reopened = drive.store();
            let inventory = reopened.inspect().unwrap();
            assert_eq!(
                fs::read(&drive.slot).unwrap(),
                b"wanted",
                "{when} pass={pass}"
            );
            assert!(inventory.backups.contains(&chosen), "{when} pass={pass}");
            for row in &inventory.backups {
                row.verify(&reopened.disk).unwrap();
            }
            let safety = inventory
                .backups
                .iter()
                .find(|row| row.kind == Kind::Safety)
                .expect("the safety copy");
            assert_eq!(
                fs::read(safety.contents().join("saves/slot")).unwrap(),
                b"current",
                "{when} pass={pass}"
            );
            let folded = fs::read_dir(reopened.base().join("set-aside"))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect::<Vec<_>>();
            let [aside] = folded.as_slice() else {
                panic!("{when} pass={pass}: {folded:?}");
            };
            let aside_name = aside.file_name().unwrap().to_str().unwrap();
            if let Some(digest) = &digest {
                assert_eq!(aside_name, format!("old-{digest}"), "{when} pass={pass}");
            } else {
                assert!(aside_name.starts_with("old-"), "{when}: {aside_name}");
            }
            assert_eq!(
                fs::read(aside.join("saves/new")).unwrap(),
                b"mine",
                "{when} pass={pass}"
            );
            if when != "during-removal" {
                assert_eq!(
                    fs::read(aside.join("saves/slot")).unwrap(),
                    b"current",
                    "{when} pass={pass}"
                );
            }
            assert!(!reopened.base().join("finished").exists());
        }
    }
}

#[test]
fn a_commit_rename_alone_cannot_authorize_rotation_or_cleanup() {
    for damage in ["switch.json", "chosen", "safety"] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v3");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
        for bytes in ["two", "three", "four", "five"] {
            fs::write(&drive.slot, bytes).unwrap();
            store.backup(&build, Kind::Manual).unwrap().unwrap();
        }
        let prior = store.list().unwrap();
        fs::write(&drive.slot, b"previous").unwrap();
        let source = chosen.contents().join("saves/slot");
        let reached = Rc::new(Cell::new(false));
        let seen = Rc::clone(&reached);
        let result = during(
            move |step, path| {
                if step == Step::Renamed && committing(Step::BeforeRename, path) {
                    let target = match damage {
                        "chosen" => source.clone(),
                        "safety" => path.join("safety/files/saves/slot"),
                        _ => path.join("switch.json"),
                    };
                    fs::write(target, b"broken").unwrap();
                    seen.set(true);
                }
                Ok(())
            },
            || store.restore(&chosen),
        );
        assert!(reached.get());
        assert!(
            matches!(result, Err(Error::Recovery)),
            "{damage}: {result:?}"
        );
        drop(store);
        for _ in 0..2 {
            let reopened = drive.store();
            assert!(matches!(reopened.inspect(), Err(Error::Recovery)));
            assert!(matches!(reopened.check(), Err(Error::Recovery)));
            assert!(matches!(
                reopened.before(&build, false),
                Err(Error::Recovery)
            ));
            assert_eq!(reopened.backups().unwrap(), prior);
            let work = fs::read_dir(reopened.base())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| committing(Step::BeforeRename, path))
                .unwrap();
            assert_eq!(fs::read(work.join("old/saves/slot")).unwrap(), b"previous");
            assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");
            assert!(!reopened.played().try_exists().unwrap());
        }
    }

    // The replaced folder was checked right before the commit rename; a change to the live saves
    // after that check is the person's. The restore ends with the change in place and the next
    // start goes on.
    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v3");
    let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
    for bytes in ["two", "three", "four", "five"] {
        fs::write(&drive.slot, bytes).unwrap();
        store.backup(&build, Kind::Manual).unwrap().unwrap();
    }
    let prior = store.list().unwrap();
    fs::write(&drive.slot, b"previous").unwrap();
    let slot = drive.slot.clone();
    let reached = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reached);
    let result = during(
        move |step, path| {
            if step == Step::Renamed && committing(Step::BeforeRename, path) {
                fs::write(&slot, b"broken").unwrap();
                seen.set(true);
            }
            Ok(())
        },
        || store.restore(&chosen),
    );
    assert!(reached.get());
    result.unwrap();
    assert_eq!(fs::read(&drive.slot).unwrap(), b"broken");
    drop(store);
    for _ in 0..2 {
        let reopened = drive.store();
        reopened.check().unwrap();
        let inventory = reopened.inspect().unwrap();
        assert_eq!(inventory.recovery, None);
        assert_eq!(fs::read(&drive.slot).unwrap(), b"broken");
        assert_eq!(inventory.backups.len(), prior.len());
        assert!(inventory.backups.contains(&chosen));
        for row in &inventory.backups {
            row.verify(&reopened.disk).unwrap();
        }
        let safety = inventory
            .backups
            .iter()
            .find(|row| row.kind == Kind::Safety)
            .expect("the previous saves are kept as a safety copy");
        assert_eq!(
            fs::read(safety.contents().join("saves/slot")).unwrap(),
            b"previous"
        );
        assert!(!reopened.played().try_exists().unwrap());
    }
}

#[test]
fn a_damaged_published_safety_copy_keeps_the_previous_files_until_repaired() {
    for boundary in ["publication", "finished"] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v2");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
        fs::write(&drive.slot, b"current").unwrap();
        let mut safety = None;
        let reached = Rc::new(Cell::new(false));
        let seen = Rc::clone(&reached);
        let result = during(
            move |step, path| {
                if step == Step::Renamed {
                    let published = path.parent().unwrap().ends_with("backups");
                    if published {
                        safety = Some(path.join("files/saves/slot"));
                    }
                    if boundary == "publication" && published
                        || boundary == "finished" && path.ends_with("finished")
                    {
                        fs::write(safety.as_ref().unwrap(), b"damaged").unwrap();
                        seen.set(true);
                    }
                }
                Ok(())
            },
            || store.restore(&chosen),
        );
        assert!(reached.get());
        assert!(matches!(result, Err(Error::Recovery)), "{result:?}");
        let safety = store.backups().unwrap()[0].contents().join("saves/slot");
        drop(store);
        for _ in 0..2 {
            let reopened = drive.store();
            assert!(matches!(reopened.inspect(), Err(Error::Recovery)));
            assert!(matches!(
                reopened.before(&build, true),
                Err(Error::Recovery)
            ));
            let previous = fs::read_dir(reopened.base())
                .unwrap()
                .map(|item| item.unwrap().path().join("old/saves/slot"))
                .find(|file| file.is_file())
                .unwrap();
            assert_eq!(fs::read(previous).unwrap(), b"current");
            assert_eq!(fs::read(&safety).unwrap(), b"damaged");
            assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");
        }
        fs::write(safety, b"current").unwrap();
        let repaired = drive.store();
        assert_eq!(
            repaired.inspect().unwrap().recovery,
            Some(Recovery::Restored)
        );
        assert_eq!(repaired.inspect().unwrap().recovery, None);
        assert_eq!(
            receipts(&repaired),
            [
                (Kind::Safety, b"current".to_vec()),
                (Kind::Manual, b"wanted".to_vec()),
            ]
        );
    }
}

#[test]
fn a_broken_safety_copy_never_releases_the_original_or_allows_a_start() {
    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v2");
    let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
    fs::write(&drive.slot, b"current").unwrap();
    let failure = during(publication, || store.restore(&chosen)).unwrap_err();
    assert_eq!(failure.interrupted(), Some(Interrupted::Cleanup));
    let pending = fs::read_dir(store.base())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.join("switch.json").is_file())
        .unwrap();
    drop(store);
    let safety = pending.join("safety/files/saves/slot");
    fs::write(&safety, b"damaged").unwrap();
    for _ in 0..2 {
        let reopened = drive.store();
        assert!(matches!(reopened.inspect(), Err(Error::Recovery)));
        assert!(matches!(reopened.check(), Err(Error::Recovery)));
        assert!(matches!(
            reopened.before(&build, true),
            Err(Error::Recovery)
        ));
        assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");
        assert_eq!(
            fs::read(pending.join("old/saves/slot")).unwrap(),
            b"current"
        );
        assert_eq!(fs::read(&safety).unwrap(), b"damaged");
        assert_eq!(
            fs::read(chosen.contents().join("saves/slot")).unwrap(),
            b"wanted"
        );
    }
}

/// Gives the one record in the store what a restart of the computer gives its drive, another
/// device number, wherever the record holds one, and the name that goes with its bytes. Returns the
/// record as it was.
fn restarted(base: &Path) -> serde_json::Value {
    let holder = fs::read_dir(base)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_file() || path.join("switch.json").is_file())
        .unwrap();
    let record = if holder.is_file() {
        holder.clone()
    } else {
        holder.join("switch.json")
    };
    let written: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    let mut next = written.clone();
    for name in ["installed", "parent", "work", "previous"] {
        if let Some([device, _number]) = next[name].as_array_mut().map(Vec::as_mut_slice) {
            *device = (device.as_u64().unwrap() + 1).into();
        }
    }
    let bytes = serde_json::to_vec(&next).unwrap();
    fs::write(&record, &bytes).unwrap();
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &bytes);
    let digest: [u8; 32] = digest.as_ref().try_into().unwrap();
    let digest = crate::engine::fetch::Sha256::from(digest);
    let name = holder.file_name().unwrap().to_str().unwrap();
    let (kind, _old) = name.rsplit_once('-').unwrap();
    let end = if record == holder { ".json" } else { "" };
    fs::rename(&holder, base.join(format!("{kind}-{digest}{end}"))).unwrap();
    written
}

#[test]
fn a_restore_cut_off_before_a_restart_of_the_computer_is_finished_or_undone_after_it() {
    #[derive(Clone, Copy, Debug)]
    enum Cut {
        Installed,
        Verified,
        Cleaned,
    }
    for cut in [Cut::Installed, Cut::Verified, Cut::Cleaned] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v1");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
        fs::write(&drive.slot, b"current").unwrap();
        // Nothing after the cut happens, the undoing of the call itself included.
        let mut is_cut = false;
        let reached = Rc::new(Cell::new(false));
        let seen = Rc::clone(&reached);
        let failure = during(
            move |step, path| {
                is_cut |= match cut {
                    Cut::Installed => committing(step, path),
                    Cut::Verified => publication(step, path).is_err(),
                    Cut::Cleaned => step == Step::Unlink && path.ends_with("old/saves/slot"),
                };
                if is_cut {
                    seen.set(true);
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                Ok(())
            },
            || store.restore(&chosen),
        );
        failure.unwrap_err();
        assert!(reached.get(), "{cut:?}");
        let base = store.base();
        drop(store);
        let record = restarted(&base);
        for name in ["installed", "parent", "work", "previous"] {
            assert!(record[name].is_u64(), "{cut:?}: {name} is {}", record[name]);
        }
        let (decision, active) = match cut {
            Cut::Installed => (Recovery::RolledBack, "current"),
            Cut::Verified | Cut::Cleaned => (Recovery::Restored, "wanted"),
        };
        let reopened = drive.store();
        assert_eq!(
            reopened.inspect().unwrap().recovery,
            Some(decision),
            "{cut:?}"
        );
        assert_eq!(fs::read(&drive.slot).unwrap(), active.as_bytes());
        assert_eq!(reopened.inspect().unwrap().recovery, None);
        drop(reopened.before(&build, true).unwrap());
    }
}

#[test]
fn rollback_cannot_put_the_original_into_a_replaced_parent() {
    for replace in [false, true] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v1");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
        fs::write(&drive.slot, b"current").unwrap();
        let title = store.title();
        let root = store.root();
        let error = during(
            move |step, path| {
                if step == Step::BeforeRename && path == title {
                    return Err(io::ErrorKind::StorageFull.into());
                }
                Ok(())
            },
            || store.restore(&chosen),
        );
        assert!(matches!(error, Err(Error::Recovery)));
        drop(store);
        assert!(!drive.slot.try_exists().unwrap());
        if replace {
            fs::rename(&root, root.with_file_name("previous")).unwrap();
            fs::create_dir_all(&root).unwrap();
        }
        for pass in 0..2 {
            let reopened = drive.store();
            if replace {
                assert!(matches!(reopened.check(), Err(Error::Recovery)));
                assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
                let old = fs::read_dir(reopened.base())
                    .unwrap()
                    .map(|entry| entry.unwrap().path().join("old/saves/slot"))
                    .find(|path| path.is_file())
                    .unwrap();
                assert_eq!(fs::read(old).unwrap(), b"current");
            } else {
                let inventory = reopened.inspect().unwrap();
                assert_eq!(
                    inventory.recovery,
                    (pass == 0).then_some(Recovery::RolledBack)
                );
                assert_eq!(inventory.backups, std::slice::from_ref(&chosen));
                assert_eq!(fs::read(&drive.slot).unwrap(), b"current");
            }
        }
    }
}

#[test]
fn the_last_recovery_write_stays_in_the_held_folder() {
    for rollback in [true, false] {
        for swap in [false, true] {
            let drive = Drive::new();
            let store = drive.store();
            let build = Build::official("v2");
            let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
            fs::write(&drive.slot, b"current").unwrap();
            let title = store.title();
            let failure = during(
                move |step, path| {
                    if rollback {
                        if step == Step::BeforeRename && path == title {
                            return Err(io::ErrorKind::PermissionDenied.into());
                        }
                        Ok(())
                    } else {
                        publication(step, path)
                    }
                },
                || store.restore(&chosen),
            );
            failure.unwrap_err();
            let outside = drive.folders.data.with_file_name("outside");
            fs::create_dir_all(outside.join("saves")).unwrap();
            fs::write(outside.join("saves/slot"), b"untouched").unwrap();
            let parent = if rollback {
                store.root()
            } else {
                store.base().join("finished/old")
            };
            drop(store);
            let reached = Rc::new(Cell::new(false));
            let seen = Rc::clone(&reached);
            let target = outside.clone();
            let victim = parent.clone();
            let reopened = drive.store();
            let result = during(
                move |step, path| {
                    let matched = if rollback {
                        step == Step::BeforeRename && path == victim.join("00000000")
                    } else {
                        step == Step::Unlink && path == victim.join("saves/slot")
                    };
                    if matched && !seen.replace(true) && swap {
                        let moved = victim.with_file_name("displaced");
                        #[cfg(target_os = "linux")]
                        {
                            fs::rename(&victim, moved).unwrap();
                            std::os::unix::fs::symlink(&target, &victim).unwrap();
                        }
                        #[cfg(windows)]
                        {
                            fs::rename(&victim, moved).unwrap_err();
                            assert!(victim.symlink_metadata().unwrap().is_dir());
                            assert_eq!(fs::read(target.join("saves/slot")).unwrap(), b"untouched");
                        }
                    }
                    Ok(())
                },
                || reopened.inspect(),
            );
            assert!(reached.get());
            if swap && cfg!(target_os = "linux") {
                result.unwrap_err();
                assert_eq!(fs::read_link(&parent).unwrap(), outside);
                reopened.before(&build, true).unwrap_err();
            } else {
                let inventory = result.unwrap();
                let (decision, active) = if rollback {
                    (Recovery::RolledBack, "current")
                } else {
                    (Recovery::Restored, "wanted")
                };
                assert_eq!(inventory.recovery, Some(decision));
                assert_eq!(fs::read(&drive.slot).unwrap(), active.as_bytes());
                assert_eq!(reopened.inspect().unwrap().recovery, None);
            }
            assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
            assert_eq!(fs::read_dir(outside.join("saves")).unwrap().count(), 1);
            assert_eq!(fs::read(outside.join("saves/slot")).unwrap(), b"untouched");
        }
    }
}
