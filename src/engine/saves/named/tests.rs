use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::super::harness::{Drive, seed, seen, tree, work_gone};
use super::super::switch::tests::safety::{killed, stopped};
use super::super::{
    Backup, Destination, Error, Interrupted, Kind, NamedSet, NamedSource, Saves, SetError,
    SetResult, Settings, Source,
};
use crate::engine::saves::{Step, during};

type Stop = Box<dyn FnMut(Step, &Path) -> bool>;
type StopCase = (&'static str, Stop);

fn run_stop<T>(mut predicate: Stop, run: impl FnOnce() -> T) -> (T, bool) {
    let reached = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reached);
    let result = during(
        move |step, path| {
            if !seen.get() && predicate(step, path) {
                seen.set(true);
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        },
        run,
    );
    (result, reached.get())
}

fn same(name: &'static str, step: Step, path: PathBuf) -> StopCase {
    (name, Box::new(move |seen, at| seen == step && at == path))
}

fn copy_stops(base: &Path) -> Vec<StopCase> {
    let named = base.join("named");
    let staged = base.join("set-work/staged");
    let target = named.join("1");
    vec![
        same(
            "create store",
            Step::Create,
            base.parent().unwrap().to_owned(),
        ),
        same("create base", Step::Create, base.to_owned()),
        (
            "create named",
            Box::new({
                let named = named.clone();
                move |step, path| step == Step::Create && path == named
            }),
        ),
        same("create work", Step::Create, base.join("set-work")),
        same("create job", Step::Create, base.join("set-work/job.json")),
        same("create next", Step::Create, base.join("set-work/next.json")),
        (
            "before counter",
            Box::new({
                let path = named.join("next.json");
                move |step, at| step == Step::BeforeRename && at == path
            }),
        ),
        (
            "after counter",
            Box::new({
                let path = named.join("next.json");
                move |step, at| step == Step::Renamed && at == path
            }),
        ),
        same("create staged", Step::Create, staged.clone()),
        same("create files", Step::Create, staged.join("files")),
        (
            "create staged slot",
            Box::new({
                let path = staged.join("files/saves/slot");
                move |step, at| step == Step::Create && at == path
            }),
        ),
        same("create record", Step::Create, staged.join("record.json")),
        same("read record", Step::Read, staged.join("record.json")),
        (
            "before publish",
            Box::new({
                let path = target.clone();
                move |step, at| step == Step::BeforeRename && at == path
            }),
        ),
        (
            "after publish",
            Box::new({
                let path = target.clone();
                move |step, at| step == Step::Renamed && at == path
            }),
        ),
        same(
            "read published record",
            Step::Read,
            target.join("record.json"),
        ),
        (
            "read published file",
            Box::new({
                let path = target.join("files/saves/slot");
                move |step, at| step == Step::Read && at == path
            }),
        ),
        same("unlink job", Step::Unlink, base.join("set-work/job.json")),
        same("removed job", Step::Removed, base.join("set-work/job.json")),
    ]
}

#[test]
fn copy_stops_at_every_step_and_reopens_whole_or_absent() {
    let count = copy_stops(Path::new("base")).len();
    for index in 0..count {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let expected = tree(&drive.shared());
        let cases = copy_stops(&drive.base());
        let (name, mut predicate) = cases.into_iter().nth(index).expect("case");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            store.copy(Source::Shared, None)
        });
        assert!(reached, "{name}: the hook did not fire");
        assert!(result.is_err(), "{name}: a stop must not report success");
        drop(store);
        drop(state);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let inventory = store.inspect().unwrap();
        assert!(work_gone(&drive), "{name}: work remains");
        assert_eq!(tree(&drive.shared()), expected, "{name}: source changed");
        assert!(inventory.named.len() <= 1, "{name}: more than one set");
        if let Some(set) = inventory.named.first() {
            assert_eq!(set.name, "Shared saves copy", "{name}");
            assert_eq!(set.source, NamedSource::Copy, "{name}");
            assert_eq!(tree(&set.contents()), expected, "{name}: contents");
            set.verify(&store.disk, store.id()).unwrap();
        }
        let again = store.inspect().unwrap();
        assert!(!again.recovered, "{name}: a second look recovered again");
        assert_eq!(again.named.len(), inventory.named.len(), "{name}");
    }
}

fn rename_stops(base: &Path) -> Vec<StopCase> {
    let named = base.join("named/1/record.json");
    let work = base.join("set-work");
    let temp = work.join("record.json");
    let mut reads = 0_u32;
    vec![
        (
            "read old record",
            Box::new({
                let named = named.clone();
                move |step, path| step == Step::Read && path == named
            }),
        ),
        same("create work", Step::Create, work.clone()),
        same("create job", Step::Create, work.join("job.json")),
        same("create temp record", Step::Create, temp.clone()),
        same("read temp record", Step::Read, temp),
        (
            "before replace",
            Box::new({
                let named = named.clone();
                move |step, path| step == Step::BeforeRename && path == named
            }),
        ),
        (
            "after replace",
            Box::new({
                let named = named.clone();
                move |step, path| step == Step::Renamed && path == named
            }),
        ),
        (
            "read new record",
            Box::new(move |step, path| {
                if step == Step::Read && path == named {
                    reads += 1;
                    reads == 4
                } else {
                    false
                }
            }),
        ),
        same("unlink job", Step::Unlink, work.join("job.json")),
        same("removed job", Step::Removed, work.join("job.json")),
    ]
}

#[test]
fn rename_stops_at_every_step_and_reopens_one_whole_name() {
    for index in 0..10 {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let shared = tree(&drive.shared());
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let set = store.copy(Source::Shared, Some("First")).unwrap();
        let expected = tree(&set.contents());
        let (name, mut predicate) = rename_stops(&drive.base()).into_iter().nth(index).unwrap();
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            store.rename(&set, "Renamed")
        });
        assert!(reached, "{name}: the hook did not fire");
        assert!(result.is_err(), "{name}: a stop must not report success");
        drop(store);
        drop(state);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let inventory = store.inspect().unwrap();
        assert!(work_gone(&drive), "{name}: work remains");
        assert_eq!(inventory.named.len(), 1, "{name}");
        let now = &inventory.named[0];
        assert!(
            now.name == "First" || now.name == "Renamed",
            "{name}: name {}",
            now.name
        );
        assert_eq!(tree(&now.contents()), expected, "{name}: contents");
        assert_eq!(tree(&drive.shared()), shared, "{name}: source changed");
        now.verify(&store.disk, store.id()).unwrap();
    }
}

fn delete_named_stops(base: &Path) -> Vec<StopCase> {
    let named = base.join("named/1");
    let work = base.join("set-work");
    let deleting = work.join("deleting");
    let record = named.join("record.json");
    let slot = named.join("files/saves/slot");
    let deleting_slot = deleting.join("files/saves/slot");
    let deleting_record = deleting.join("record.json");
    vec![
        same("read record", Step::Read, record),
        same("read file", Step::Read, slot),
        same("create work", Step::Create, work.clone()),
        same("create job", Step::Create, work.join("job.json")),
        (
            "before rename deleting",
            Box::new({
                let deleting = deleting.clone();
                move |step, path| step == Step::BeforeRename && path == deleting
            }),
        ),
        (
            "after rename deleting",
            Box::new(move |step, path| step == Step::Renamed && path == deleting),
        ),
        same("unlink slot", Step::Unlink, deleting_slot.clone()),
        same("removed slot", Step::Removed, deleting_slot),
        same("unlink record", Step::Unlink, deleting_record.clone()),
        same("removed record", Step::Removed, deleting_record),
        same("unlink job", Step::Unlink, work.join("job.json")),
        same("removed job", Step::Removed, work.join("job.json")),
    ]
}

#[test]
fn delete_named_stops_at_every_step_and_keeps_every_other_set_and_backup() {
    for index in 0..12 {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let expected = tree(&drive.shared());
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let first = store.copy(Source::Shared, Some("First")).unwrap();
        let second = store.copy(Source::Shared, Some("Second")).unwrap();
        let backup = store
            .backup(&drive.official(), Kind::Manual)
            .unwrap()
            .unwrap();
        let second_expected = tree(&second.contents());
        let (name, mut predicate) = delete_named_stops(&drive.base())
            .into_iter()
            .nth(index)
            .unwrap();
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            store.delete_named(&first)
        });
        assert!(reached, "{name}: the hook did not fire");
        assert!(result.is_err(), "{name}: a stop must not report success");
        drop(store);
        drop(state);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let inventory = store.inspect().unwrap();
        assert!(work_gone(&drive), "{name}: work remains");
        assert_eq!(
            inventory.backups.as_slice(),
            std::slice::from_ref(&backup),
            "{name}"
        );
        let second = inventory
            .named
            .iter()
            .find(|set| set.number() == second.number())
            .expect("the other set");
        assert_eq!(second.name, "Second", "{name}");
        assert_eq!(tree(&second.contents()), second_expected, "{name}");
        let first_left = inventory
            .named
            .iter()
            .find(|set| set.number() == first.number());
        let before_rename = matches!(
            name,
            "read record" | "read file" | "create work" | "create job" | "before rename deleting"
        );
        match first_left {
            Some(set) => {
                assert_eq!(set.name, "First", "{name}");
                if before_rename {
                    assert_eq!(tree(&set.contents()), expected, "{name}");
                    set.verify(&store.disk, store.id()).unwrap();
                } else {
                    // A refusal that came later put what was left back in its place, listed.
                    assert!(
                        matches!(name, "unlink slot" | "removed slot" | "unlink record"),
                        "{name}: the set stayed in the list"
                    );
                    assert!(
                        set.contents()
                            .parent()
                            .unwrap()
                            .join("record.json")
                            .is_file(),
                        "{name}: no record came back"
                    );
                    if set.contents().is_dir() {
                        for (path, bytes) in tree(&set.contents()) {
                            assert_eq!(expected.get(&path), Some(&bytes), "{name}: {path:?}");
                        }
                    }
                }
                assert!(
                    !drive.base().join("set-aside").exists(),
                    "{name}: the set went to set-aside"
                );
            }
            None => {
                assert!(
                    matches!(
                        name,
                        "after rename deleting" | "removed record" | "unlink job" | "removed job"
                    ),
                    "{name}: the set left the list"
                );
                assert!(
                    !drive.base().join("set-aside").exists(),
                    "{name}: the set went to set-aside"
                );
            }
        }
    }
}

fn delete_own_stops(base: &Path) -> Vec<StopCase> {
    let root = base.join("sets/larp");
    let title = root.join("0000A1B2");
    let work = base.join("set-work");
    let deleting = work.join("deleting");
    let deleting_title = deleting.join("0000A1B2");
    let slot = title.join("saves/slot");
    let deleting_slot = deleting_title.join("saves/slot");
    vec![
        same("read file", Step::Read, slot),
        same("create work", Step::Create, work.clone()),
        same("create job", Step::Create, work.join("job.json")),
        same("create ended", Step::Create, base.join("ended")),
        same(
            "create ended record",
            Step::Create,
            base.join("ended/larp.new"),
        ),
        same("read ended record", Step::Read, base.join("ended/larp.new")),
        same(
            "before rename ended",
            Step::BeforeRename,
            base.join("ended/larp.json"),
        ),
        same(
            "after rename ended",
            Step::Renamed,
            base.join("ended/larp.json"),
        ),
        (
            "before rename deleting",
            Box::new({
                let deleting = deleting.clone();
                move |step, path| step == Step::BeforeRename && path == deleting
            }),
        ),
        (
            "after rename deleting",
            Box::new(move |step, path| step == Step::Renamed && path == deleting),
        ),
        same("unlink slot", Step::Unlink, deleting_slot.clone()),
        same("removed slot", Step::Removed, deleting_slot),
        (
            "unlink title",
            Box::new(move |step, at| step == Step::Unlink && at == deleting_title),
        ),
        same("unlink job", Step::Unlink, work.join("job.json")),
        same("removed job", Step::Removed, work.join("job.json")),
    ]
}

#[test]
fn delete_own_stops_at_every_step_and_keeps_backups_and_shared() {
    for index in 0..delete_own_stops(Path::new("base")).len() {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let shared = tree(&drive.shared());
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let private = store.separate().unwrap();
        private.select(state.settings_mut()).unwrap();
        state.save().unwrap();
        let expected = tree(&private.title());
        let backup = private
            .backup(&drive.official(), Kind::Manual)
            .unwrap()
            .unwrap();
        let (name, mut predicate) = delete_own_stops(&drive.base())
            .into_iter()
            .nth(index)
            .unwrap();
        let build = drive.official();
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            let mut settings = state.settings().clone();
            let outcome = private.delete_own_set(&build, &mut settings);
            if outcome.is_ok() {
                *state.settings_mut() = settings;
                state.save().unwrap();
            }
            outcome
        });
        assert!(reached, "{name}: the hook did not fire");
        assert!(result.is_err(), "{name}: a stop must not report success");
        drop(private);
        drop(store);
        drop(state);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let inventory = store.inspect().unwrap();
        assert!(work_gone(&drive), "{name}: work remains");
        assert_eq!(tree(&drive.shared()), shared, "{name}: shared changed");
        assert_eq!(
            inventory.backups.as_slice(),
            std::slice::from_ref(&backup),
            "{name}: backups"
        );
        let title = drive.base().join("sets/larp/0000A1B2");
        let before_rename = matches!(
            name,
            "read file"
                | "create work"
                | "create job"
                | "create ended"
                | "create ended record"
                | "read ended record"
                | "before rename ended"
                | "after rename ended"
                | "before rename deleting"
        );
        if title.exists() {
            let left = tree(&title);
            let progress = left.iter().any(|(path, stamp)| {
                stamp.is_some() && path.starts_with("saves") && path != Path::new("saves")
            });
            if progress {
                assert_eq!(inventory.stored, [String::new()], "{name}");
            } else {
                assert!(inventory.stored.is_empty(), "{name}: still stored");
            }
            if before_rename {
                assert_eq!(left, expected, "{name}: contents");
            } else {
                // A refusal that came later put what was left back in its place.
                assert!(
                    matches!(name, "unlink slot" | "removed slot" | "unlink title"),
                    "{name}: the set stayed in its place"
                );
                for (path, bytes) in left {
                    assert_eq!(expected.get(&path), Some(&bytes), "{name}: {path:?}");
                }
            }
        } else {
            assert!(
                matches!(name, "after rename deleting" | "unlink job" | "removed job"),
                "{name}: the set left its place"
            );
            assert!(inventory.stored.is_empty(), "{name}: still stored");
        }
        assert_eq!(store.is_private(), title.exists(), "{name}: choice");
    }
}

#[test]
fn a_stop_after_the_own_set_was_removed_and_before_the_settings_saved_ends_its_choice() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let build = drive.official();
    let private = store.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let backup = private.backup(&build, Kind::Manual).unwrap().unwrap();
    let shared = tree(&drive.shared());
    // The delete finishes, then the stop comes before the caller writes the settings: only the
    // in-memory copy ended the choice and the file still names the build's own saves.
    let mut unsaved = state.settings().clone();
    private.delete_own_set(&build, &mut unsaved).unwrap();
    assert!(!unsaved.uses_private_saves(&drive.folders.data, drive.title()));
    drop(private);
    drop(store);
    drop(state);
    let config = drive.folders.config.join("settings.json");
    let before = std::fs::read(&config).unwrap();
    let on_disk = crate::engine::state::Settings::load(&drive.folders.config).settings;
    assert!(on_disk.uses_private_saves(&drive.folders.data, drive.title()));
    // The next opening ends that choice in the settings it hands out without writing them, and
    // the store keeps its record while the file still names the build's own saves.
    let mut state = drive.open();
    assert!(
        !state
            .settings()
            .uses_private_saves(&drive.folders.data, drive.title())
    );
    assert_eq!(
        std::fs::read(&config).unwrap(),
        before,
        "open wrote settings"
    );
    assert!(
        drive.base().join("ended/larp.json").is_file(),
        "the record went before the settings were saved"
    );
    let store = drive.saves(&mut state);
    assert!(!store.is_private());
    assert_eq!(store.title(), drive.shared());
    // A record that another program holds during a look says nothing about its choice.
    let ended = drive.base().join("ended/larp.json");
    during(holding(ended, Step::Read), || store.inspect()).unwrap();
    let inventory = store.inspect().unwrap();
    assert_eq!(inventory.stored, Vec::<String>::new());
    assert_eq!(inventory.backups, [backup]);
    assert_eq!(tree(&drive.shared()), shared);
    assert!(work_gone(&drive));
    assert!(
        drive.base().join("ended/larp.json").is_file(),
        "a look removed the record the file still needs"
    );
    // Saving the settings without the choice makes the record stale: the next look removes it.
    state.save().unwrap();
    let saved = crate::engine::state::Settings::load(&drive.folders.config).settings;
    assert!(!saved.uses_private_saves(&drive.folders.data, drive.title()));
    drop(store);
    drop(state);
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    assert!(!store.is_private());
    store.inspect().unwrap();
    assert!(!drive.base().join("ended").exists());
}

#[test]
fn a_settings_file_that_cannot_be_written_stops_no_start() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let build = drive.official();
    let store = drive.saves(&mut state);
    let private = store.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let mut unsaved = state.settings().clone();
    private.delete_own_set(&build, &mut unsaved).unwrap();
    drop(private);
    drop(store);
    drop(state);
    // Anything that stops the settings from being written: the temporary name is taken by a folder.
    let temp = drive.folders.config.join("settings.json.tmp");
    std::fs::create_dir_all(&temp).unwrap();
    let before = std::fs::read(drive.folders.config.join("settings.json")).unwrap();
    let state = drive.open();
    assert!(
        !state
            .settings()
            .uses_private_saves(&drive.folders.data, drive.title())
    );
    assert_eq!(
        std::fs::read(drive.folders.config.join("settings.json")).unwrap(),
        before
    );
}

#[test]
fn an_unreadable_or_half_written_ended_record_is_cleaned_and_replaced() {
    // An unreadable record left by hand is removed by the next opening and blocks no delete.
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let build = drive.official();
    let store = drive.saves(&mut state);
    let private = store.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let ended = drive.base().join("ended/larp.json");
    super::super::harness::write(&ended, b"{\"format\":1,\"tit");
    let inventory = store.inspect().unwrap();
    assert_eq!(inventory.stored, [String::new()]);
    assert!(!ended.exists(), "an unreadable record stayed");
    let before = tree(&private.title());
    let mut settings = state.settings().clone();
    private.delete_own_set(&build, &mut settings).unwrap();
    assert!(!settings.uses_private_saves(&drive.folders.data, drive.title()));
    assert_eq!(tree(&drive.shared()), before);
    let (record, _) = store
        .disk
        .load::<super::Ended>(&ended)
        .expect("the delete replaced the record");
    assert_eq!(record.title, drive.title());
    assert_eq!(record.build, None);
    drop((private, store, state));

    // A record half written by a stop is removed by the next opening and blocks no delete.
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let build = drive.official();
    let store = drive.saves(&mut state);
    let private = store.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let temp = drive.base().join("ended/larp.new");
    let truncated = temp.clone();
    let result = during(
        move |step, path| {
            if step == Step::Read && path == truncated {
                std::fs::write(&truncated, b"{\"format\":1")?;
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        },
        || {
            let mut settings = state.settings().clone();
            private.delete_own_set(&build, &mut settings).unwrap_err()
        },
    );
    assert!(
        matches!(
            result,
            crate::engine::saves::SetError::Saves(crate::engine::saves::Error::File(_))
        ),
        "a stop while the record was written must not report the delete done: {result:?}"
    );
    assert!(
        temp.is_file(),
        "the partial record is left where it was written"
    );
    assert!(
        private.title().is_dir(),
        "the delete must not start before the record"
    );
    drop((private, store, state));
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let inventory = store.inspect().unwrap();
    assert_eq!(inventory.stored, [String::new()]);
    assert!(!drive.base().join("ended").exists());
    let mut settings = state.settings().clone();
    let private = store.separate().unwrap();
    private.delete_own_set(&build, &mut settings).unwrap();
    assert!(!settings.uses_private_saves(&drive.folders.data, drive.title()));
}

#[test]
fn successful_move_uses_restore_safety_and_removes_the_named_set() {
    for to in [Destination::Shared, Destination::Own] {
        let drive = Drive::new();
        seed(&drive.shared(), b"old");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let named = store.copy(Source::Shared, Some("Moved")).unwrap();
        let expected_new = tree(&named.contents());
        super::super::harness::write(&drive.shared().join("saves/slot"), b"current");
        let expected_old = tree(&drive.shared());
        if to == Destination::Own {
            let private = store.separate().unwrap();
            assert_eq!(tree(&private.title()), expected_old);
        }
        let build = drive.official();
        store.move_named(&named, to, &build).unwrap();
        let destination = match to {
            Destination::Shared => drive.shared(),
            Destination::Own => drive.base().join("sets/larp/0000A1B2"),
        };
        assert_eq!(tree(&destination), expected_new);
        assert_eq!(store.inspect().unwrap().named.len(), 0);
        let safety = store
            .inspect()
            .unwrap()
            .backups
            .into_iter()
            .find(|row| row.kind == Kind::Safety)
            .expect("the safety copy");
        assert_eq!(tree(&safety.contents()), expected_old);
        safety.verify(&store.disk).unwrap();
    }
}

fn move_stops(base: &Path) -> Vec<StopCase> {
    let staging = base.join("staging");
    let named = base.join("named/1");
    let backups = base.join("backups");
    let title = base
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("game/data/0000A1B2");
    let mut reads_installed = 0_u32;
    vec![
        same(
            "read source file",
            Step::Read,
            named.join("files/saves/slot"),
        ),
        same("create staging", Step::Create, staging.clone()),
        same("create safety", Step::Create, staging.join("safety")),
        same(
            "create safety files",
            Step::Create,
            staging.join("safety/files"),
        ),
        same(
            "create safety slot",
            Step::Create,
            staging.join("safety/files/saves/slot"),
        ),
        same(
            "create safety record",
            Step::Create,
            staging.join("safety/record.json"),
        ),
        same(
            "read safety record",
            Step::Read,
            staging.join("safety/record.json"),
        ),
        same(
            "read safety slot",
            Step::Read,
            staging.join("safety/files/saves/slot"),
        ),
        same("create replacement", Step::Create, staging.join("new")),
        same(
            "create replacement slot",
            Step::Create,
            staging.join("new/saves/slot"),
        ),
        same("create switch", Step::Create, staging.join("switch.json")),
        same("read switch", Step::Read, staging.join("switch.json")),
        (
            "before switch move",
            Box::new({
                let base = base.to_owned();
                move |step, path| {
                    step == Step::BeforeRename
                        && path.parent() == Some(base.as_path())
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with("switch-"))
                }
            }),
        ),
        (
            "after switch move",
            Box::new({
                let base = base.to_owned();
                move |step, path| {
                    step == Step::Renamed
                        && path.parent() == Some(base.as_path())
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with("switch-"))
                }
            }),
        ),
        (
            "before old move",
            Box::new({
                let base = base.to_owned();
                move |step, at| {
                    step == Step::BeforeRename
                        && at.file_name().and_then(|name| name.to_str()) == Some("old")
                        && at.starts_with(&base)
                }
            }),
        ),
        (
            "after old move",
            Box::new({
                let base = base.to_owned();
                move |step, at| {
                    step == Step::Renamed
                        && at.file_name().and_then(|name| name.to_str()) == Some("old")
                        && at.starts_with(&base)
                }
            }),
        ),
        (
            "before install",
            Box::new({
                let path = title.clone();
                move |step, at| step == Step::BeforeRename && at == path
            }),
        ),
        (
            "after install",
            Box::new({
                let path = title.clone();
                move |step, at| step == Step::Renamed && at == path
            }),
        ),
        (
            "read installed slot",
            Box::new({
                let path = title.join("saves/slot");
                move |step, at| {
                    if step == Step::Read && at == path {
                        reads_installed += 1;
                        reads_installed == 1
                    } else {
                        false
                    }
                }
            }),
        ),
        (
            "before verified move",
            Box::new({
                let base = base.to_owned();
                move |step, path| {
                    step == Step::BeforeRename
                        && path.parent() == Some(base.as_path())
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with("verified-"))
                }
            }),
        ),
        (
            "after verified move",
            Box::new({
                let base = base.to_owned();
                move |step, path| {
                    step == Step::Renamed
                        && path.parent() == Some(base.as_path())
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with("verified-"))
                }
            }),
        ),
        (
            "before publish safety",
            Box::new({
                let backups = backups.clone();
                move |step, path| {
                    step == Step::BeforeRename && path.parent() == Some(backups.as_path())
                }
            }),
        ),
        (
            "after publish safety",
            Box::new(move |step, path| {
                step == Step::Renamed && path.parent() == Some(backups.as_path())
            }),
        ),
        (
            "before journal",
            Box::new({
                let base = base.to_owned();
                move |step, path| {
                    step == Step::BeforeRename
                        && path.parent() == Some(base.as_path())
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with("restored-"))
                }
            }),
        ),
        (
            "after journal",
            Box::new({
                let base = base.to_owned();
                move |step, path| {
                    step == Step::Renamed
                        && path.parent() == Some(base.as_path())
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with("restored-"))
                }
            }),
        ),
        (
            "unlink named file",
            Box::new({
                let deleting = base.join("set-work/deleting");
                move |step, path| step == Step::Unlink && path.starts_with(&deleting)
            }),
        ),
        (
            "unlink old slot",
            Box::new({
                let base = base.to_owned();
                move |step, path| {
                    step == Step::Unlink
                        && path.starts_with(&base)
                        && path.ends_with("finished/old/saves/slot")
                }
            }),
        ),
        (
            "unlink journal",
            Box::new({
                let base = base.to_owned();
                move |step, path| {
                    step == Step::Unlink
                        && path.parent() == Some(base.as_path())
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.starts_with("restored-"))
                }
            }),
        ),
        (
            "remove finished",
            Box::new({
                let finished = base.join("finished");
                move |step, path| step == Step::Unlink && path == finished
            }),
        ),
    ]
}

fn no_working_left(base: &Path) -> bool {
    let names = ["staging", "writing", "finished", "retired", "set-work"];
    let Ok(mut entries) = std::fs::read_dir(base) else {
        return true;
    };
    entries.all(|entry| {
        let name = entry.unwrap().file_name();
        let name = name.to_string_lossy();
        !names.contains(&name.as_ref())
            && !name.starts_with("switch-")
            && !name.starts_with("verified-")
            && !name.starts_with("restored-")
            && !name.starts_with("rolled-back-")
    })
}

#[test]
fn move_stops_at_every_step_and_reopens_old_or_new_whole() {
    let count = {
        let drive = Drive::new();
        move_stops(&drive.base()).len()
    };
    for index in 0..count {
        let drive = Drive::new();
        seed(&drive.shared(), b"old");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let named = store.copy(Source::Shared, Some("Moved")).unwrap();
        let expected_new = tree(&named.contents());
        super::super::harness::write(&drive.shared().join("saves/slot"), b"current");
        let expected_old = tree(&drive.shared());
        let build = drive.official();
        let prior = store.backup(&build, Kind::Manual).unwrap().unwrap();
        let (name, mut predicate) = move_stops(&drive.base()).into_iter().nth(index).unwrap();
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            store.move_named(&named, Destination::Shared, &build)
        });
        assert!(reached, "{name}: the hook did not fire");
        assert!(result.is_err(), "{name}: a stop must not report success");
        drop(store);
        drop(state);
        for pass in 0..2 {
            let mut state = drive.open();
            let store = drive.saves(&mut state);
            let inventory = store.inspect().unwrap();
            assert!(no_working_left(&drive.base()), "{name} pass {pass}");
            let source = inventory.named.iter().find(|set| set.name == "Moved");
            let destination = tree(&drive.shared());
            let safety: Vec<_> = inventory
                .backups
                .iter()
                .filter(|row| row.kind == Kind::Safety)
                .collect();
            if let Some(set) = source {
                assert_eq!(destination, expected_old, "{name} pass {pass}");
                assert!(safety.is_empty(), "{name} pass {pass}: safety without move");
                assert_eq!(tree(&set.contents()), expected_new, "{name} pass {pass}");
                set.verify(&store.disk, store.id()).unwrap();
            } else {
                assert_eq!(destination, expected_new, "{name} pass {pass}");
                assert_eq!(safety.len(), 1, "{name} pass {pass}: safety");
                assert_eq!(
                    tree(&safety[0].contents()),
                    expected_old,
                    "{name} pass {pass}: safety contents"
                );
            }
            assert!(
                inventory.backups.contains(&prior),
                "{name} pass {pass}: old backup lost"
            );
            for row in &inventory.backups {
                row.verify(&store.disk).unwrap();
            }
        }
    }
}

#[test]
fn delete_named_removes_only_the_chosen_set_and_links_refuse_it() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let first = store.copy(Source::Shared, Some("First")).unwrap();
    let second = store.copy(Source::Shared, Some("Second")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            drive.shared().join("saves/slot"),
            second.contents().join("saves/link"),
        )
        .unwrap();
        let before = tree(&second.contents());
        assert!(matches!(
            store.delete_named(&second),
            Err(SetError::Saves(Error::Unsafe))
        ));
        assert_eq!(tree(&second.contents()), before);
        std::fs::remove_file(second.contents().join("saves/link")).unwrap();
    }
    store.delete_named(&first).unwrap();
    let inventory = store.inspect().unwrap();
    assert_eq!(
        inventory
            .named
            .iter()
            .map(super::NamedSet::number)
            .collect::<Vec<_>>(),
        [second.number()]
    );
    assert!(matches!(
        store.delete_named(&first),
        Err(SetError::Saves(Error::Changed))
    ));
}

#[test]
fn delete_own_ends_the_private_choice_and_keeps_backups() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let build = drive.official();
    let private = store.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let backup = private.backup(&build, Kind::Manual).unwrap().unwrap();
    let private_tree = tree(&private.title());
    let mut settings = state.settings().clone();
    private.delete_own_set(&build, &mut settings).unwrap();
    *state.settings_mut() = settings;
    state.save().unwrap();
    drop(private);
    drop(store);
    drop(state);
    let mut state = drive.open();
    assert!(
        !state
            .settings()
            .uses_private_saves(&drive.folders.data, drive.title())
    );
    let store = drive.saves(&mut state);
    assert!(!store.is_private());
    assert_eq!(tree(&store.title()), tree(&drive.shared()));
    let inventory = store.inspect().unwrap();
    assert_eq!(inventory.stored.len(), 0);
    assert_eq!(inventory.backups, [backup]);
    assert_eq!(tree(&drive.shared()), private_tree);
}

#[test]
fn busy_and_stale_operations_leave_the_store_unchanged() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let set = store.copy(Source::Shared, None).unwrap();
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .open(drive.folders.data.join("game.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let before = tree(&drive.folders.data);
    assert!(matches!(
        store.copy(Source::Shared, Some("Again")),
        Err(SetError::Saves(Error::Busy))
    ));
    assert!(matches!(
        store.rename(&set, "Other"),
        Err(SetError::Saves(Error::Busy))
    ));
    assert!(matches!(
        store.delete_named(&set),
        Err(SetError::Saves(Error::Busy))
    ));
    assert!(matches!(
        store.move_named(&set, Destination::Shared, &drive.official()),
        Err(SetError::Saves(Error::Busy))
    ));
    assert_eq!(tree(&drive.folders.data), before);
    drop(lock);
    let stale = set.clone();
    store.rename(&set, "New").unwrap();
    assert!(matches!(
        store.delete_named(&stale),
        Err(SetError::Saves(Error::Changed))
    ));
}

#[test]
fn names_are_text_for_people_and_never_duplicate_ignoring_case() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let first = store.copy(Source::Shared, None).unwrap();
    assert_eq!(first.name, "Shared saves copy");
    let second = store.copy(Source::Shared, None).unwrap();
    assert_eq!(second.name, "Shared saves copy 2");
    assert!(matches!(
        store.copy(Source::Shared, Some("shared SAVES COPY 2")),
        Err(SetError::NameTaken)
    ));
    for bad in [
        "",
        "a\nb",
        "a\rb",
        "a\tb",
        "   ",
        "\u{200b}",
        "\u{200c}\u{200d}",
    ] {
        assert!(
            matches!(store.rename(&first, bad), Err(SetError::BadName)),
            "{bad:?}"
        );
        assert!(
            matches!(
                store.copy(Source::Shared, Some(bad)),
                Err(SetError::BadName)
            ),
            "copy {bad:?}"
        );
    }
    let eighty = "x".repeat(80);
    let renamed = store.rename(&first, &eighty).unwrap();
    assert_eq!(renamed.name, eighty);
    assert!(matches!(
        store.rename(&renamed, &format!("{eighty}y")),
        Err(SetError::BadName)
    ));
    assert_eq!(renamed.source, NamedSource::Copy);
    assert!(renamed.seconds > 0);
    assert_ne!(renamed.date().as_str(), "");
    let backup = store
        .backup(&drive.official(), Kind::Manual)
        .unwrap()
        .unwrap();
    let from_backup = store.copy(Source::Backup(&backup), None).unwrap();
    assert_eq!(from_backup.name, "Shared saves copy");
    let from_named = store.copy(Source::Named(&second), None).unwrap();
    assert_eq!(from_named.name, "Shared saves copy 2 copy");
    let from_own = store.copy(Source::Own(&drive.official()), None);
    assert!(matches!(from_own, Err(SetError::Saves(Error::Empty))));
    // The repository's own name fold, not a second one: sharp s and its uppercase pair clash.
    drop(store.copy(Source::Shared, Some("Straße")).unwrap());
    assert!(matches!(
        store.copy(Source::Shared, Some("STRASSE")),
        Err(SetError::NameTaken)
    ));
}

fn backup_stops(drive: &Drive, folder: &Path) -> Vec<StopCase> {
    let work = drive.base().join("set-work");
    let deleting = work.join("deleting");
    let record = folder.join("record.json");
    let slot = deleting.join("files/saves/slot");
    let deleted_record = deleting.join("record.json");
    vec![
        (
            "read record",
            Box::new({
                let path = record;
                move |step, at| step == Step::Read && at == path
            }),
        ),
        same("create work", Step::Create, work.clone()),
        same("create job", Step::Create, work.join("job.json")),
        same(
            "before rename deleting",
            Step::BeforeRename,
            deleting.clone(),
        ),
        same("after rename deleting", Step::Renamed, deleting),
        same("unlink slot", Step::Unlink, slot.clone()),
        same("removed slot", Step::Removed, slot),
        same("unlink record", Step::Unlink, deleted_record.clone()),
        same("removed record", Step::Removed, deleted_record),
    ]
}

#[test]
fn delete_backup_stops_at_every_step_and_keeps_the_other_backup() {
    let count = {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let first = store
            .backup(&drive.official(), Kind::Manual)
            .unwrap()
            .unwrap();
        let folder = first.contents().parent().unwrap().to_owned();
        backup_stops(&drive, &folder).len()
    };
    for index in 0..count {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let build = drive.official();
        let first = store.backup(&build, Kind::Manual).unwrap().unwrap();
        super::super::harness::write(&drive.shared().join("saves/slot"), b"two");
        let second = store.backup(&build, Kind::Manual).unwrap().unwrap();
        let shared = tree(&drive.shared());
        let folder = first.contents().parent().unwrap().to_owned();
        let folder_slot = folder.join("files/saves/slot");
        let folder_record = folder.join("record.json");
        let (name, mut predicate) = backup_stops(&drive, &folder)
            .into_iter()
            .nth(index)
            .unwrap();
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            store.delete_backup(&first)
        });
        assert!(reached, "{name}: the hook did not fire");
        assert!(result.is_err(), "{name}: a stop must not report success");
        drop(store);
        drop(state);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let inventory = store.inspect().unwrap();
        assert!(work_gone(&drive), "{name}: work remains");
        assert!(
            !drive.base().join("retired").exists(),
            "{name}: retired remains"
        );
        assert!(
            !drive.base().join("set-aside").exists(),
            "{name}: nothing went to set-aside"
        );
        let listed = inventory
            .backups
            .iter()
            .any(|row| row.identity() == first.identity());
        let other = inventory
            .backups
            .iter()
            .find(|row| row.identity() == second.identity())
            .expect("the other backup");
        other.verify(&store.disk).unwrap();
        assert_eq!(tree(&drive.shared()), shared, "{name}: shared changed");
        if matches!(
            name,
            "read record" | "create work" | "create job" | "before rename deleting"
        ) {
            assert!(listed, "{name}: the backup left the list");
            assert!(folder_slot.exists(), "{name}");
            assert!(folder_record.exists(), "{name}");
            first.verify(&store.disk).unwrap();
        } else if name == "after rename deleting" {
            assert!(!listed, "{name}: the backup is still listed");
            assert!(!folder.exists(), "{name}");
        } else if name == "removed record" {
            assert!(!listed, "{name}: no record is left to list");
            assert!(!folder_record.exists(), "{name}");
        } else {
            assert!(listed, "{name}: what the refusal left is not listed again");
            assert!(folder_record.is_file(), "{name}");
        }
        for row in &inventory.backups {
            if row.identity() != first.identity() {
                row.verify(&store.disk).unwrap();
            }
        }
    }
}

/// Makes one file inside the set unremovable: a folder without write rights on Unix, a read-only
/// file on Windows.
#[cfg(unix)]
fn make_unremovable(contents: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let blocked = contents.join("saves");
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o500)).unwrap();
    blocked
}

#[cfg(unix)]
fn make_removable(blocked: &Path) {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(blocked, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(windows)]
fn make_unremovable(contents: &Path) -> PathBuf {
    let blocked = contents.join("saves/slot");
    let mut permissions = std::fs::metadata(&blocked).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&blocked, permissions).unwrap();
    blocked
}

#[cfg(windows)]
#[expect(
    clippy::permissions_set_readonly_false,
    reason = "the test clears the read-only attribute of a file it made read-only"
)]
fn make_removable(blocked: &Path) {
    let mut permissions = std::fs::metadata(blocked).unwrap().permissions();
    permissions.set_readonly(false);
    std::fs::set_permissions(blocked, permissions).unwrap();
}

#[test]
fn a_delete_that_cannot_remove_a_file_keeps_the_entry_listed_and_says_why() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let build = drive.official();

    let first = store.copy(Source::Shared, Some("First")).unwrap();
    let second = store.copy(Source::Shared, Some("Second")).unwrap();
    let expected = tree(&first.contents());
    let blocked = make_unremovable(&first.contents());
    let error = store.delete_named(&first).unwrap_err();
    assert!(
        matches!(error, SetError::Saves(Error::Removal(_))),
        "named: {error:?}"
    );
    assert_eq!(tree(&first.contents()), expected, "named: bytes changed");
    assert!(
        store
            .inspect()
            .unwrap()
            .named
            .iter()
            .any(|set| set.number() == first.number()),
        "named: the set left its list"
    );
    assert!(work_gone(&drive), "named: work left");
    // Nothing refused blocks the next delete, look, start or backup.
    store.delete_named(&second).unwrap();
    store.backup(&build, Kind::Manual).unwrap().unwrap();
    store.check().unwrap();
    make_removable(&blocked);
    store.delete_named(&first).unwrap();

    let backup = store.backup(&build, Kind::Manual).unwrap().unwrap();
    let backup_expected = tree(&backup.contents());
    let blocked = make_unremovable(&backup.contents());
    let error = store.delete_backup(&backup).unwrap_err();
    assert!(
        matches!(error, SetError::Saves(Error::Removal(_))),
        "backup: {error:?}"
    );
    assert_eq!(
        tree(&backup.contents()),
        backup_expected,
        "backup: bytes changed"
    );
    assert!(
        store.inspect().unwrap().backups.contains(&backup),
        "backup: the backup left its list"
    );
    assert!(work_gone(&drive), "backup: work left");
    make_removable(&blocked);
    store.delete_backup(&backup).unwrap();

    let private = store.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let own_expected = tree(&private.title());
    let blocked = make_unremovable(&private.title());
    let mut settings = state.settings().clone();
    let error = private.delete_own_set(&build, &mut settings).unwrap_err();
    assert!(
        matches!(error, SetError::Saves(Error::Removal(_))),
        "own: {error:?}"
    );
    assert_eq!(tree(&private.title()), own_expected, "own: bytes changed");
    assert!(
        settings.uses_private_saves(&drive.folders.data, drive.title()),
        "own: the choice ended without a delete"
    );
    assert!(
        private.inspect().unwrap().stored.contains(&String::new()),
        "own: the set left its list"
    );
    assert!(
        !drive.base().join("ended").exists(),
        "own: an ended record was written for a refused delete"
    );
    assert!(work_gone(&drive), "own: work left");
    make_removable(&blocked);
    private.delete_own_set(&build, &mut settings).unwrap();
    assert!(!settings.uses_private_saves(&drive.folders.data, drive.title()));
}

#[test]
fn a_delete_refused_after_it_began_leaves_what_is_left_in_its_place_and_reports_it() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let set = store.copy(Source::Shared, Some("First")).unwrap();
    let expected = tree(&set.contents());
    let removing = drive.base().join("set-work/deleting/files/storage/extra");
    let result = during(
        move |step, path| {
            if step == Step::Unlink && path == removing {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok(())
        },
        || store.delete_named(&set),
    );
    assert!(
        matches!(result, Err(SetError::Saves(Error::Left(_)))),
        "a refusal that came later must report itself: {result:?}"
    );
    assert_eq!(
        tree(&set.contents()),
        expected,
        "what was left did not come back"
    );
    assert!(
        store
            .inspect()
            .unwrap()
            .named
            .iter()
            .any(|row| row.number() == set.number()),
        "the set left its list"
    );
    assert!(work_gone(&drive));
    assert!(!drive.base().join("set-aside").exists());
    // Once the refusal is over, the same delete finishes.
    store.delete_named(&set).unwrap();
    assert!(
        store.inspect().unwrap().named.is_empty(),
        "the set is still listed"
    );
}

#[test]
fn a_set_that_no_longer_matches_its_record_is_never_deleted_but_set_aside_whole() {
    for (name, before) in [
        ("saves/newcomer", false),
        ("saves/slot", false),
        ("saves/slot", true),
    ] {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let set = store.copy(Source::Shared, Some("First")).unwrap();
        let written = set.contents().join(name);
        let mut expected = tree(&set.contents());
        expected.insert(name.into(), Some(b"mine".to_vec()));
        if before {
            super::super::harness::write(&written, b"mine");
        }
        let deleting = drive.base().join("set-work/deleting");
        let result = during(
            move |step, path| {
                if step == Step::BeforeRename && path == deleting {
                    super::super::harness::write(&written, b"mine");
                }
                Ok(())
            },
            || store.delete_named(&set),
        );
        result.unwrap();
        let inventory = store.inspect().unwrap();
        assert!(
            inventory.named.is_empty(),
            "{name}: the set is still listed"
        );
        assert!(work_gone(&drive), "{name}");
        let aside = drive.base().join("set-aside/named-1");
        assert_eq!(tree(&aside.join("files")), expected, "{name}");
        assert!(aside.join("record.json").is_file(), "{name}");
    }
}

#[test]
fn a_save_written_into_a_set_whose_removal_has_begun_stays() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let set = store.copy(Source::Shared, None).unwrap();
    let files = drive.base().join("set-work/deleting/files");
    let written = Rc::new(Cell::new(false));
    let seen = Rc::clone(&written);
    let result = during(
        move |step, path| {
            if step == Step::Removed && path == files.join("storage/extra") {
                std::fs::write(files.join("saves/slot"), b"mine")?;
                seen.set(true);
            }
            Ok(())
        },
        || store.delete_named(&set),
    );
    assert!(written.get(), "the hook did not fire");
    result.unwrap();
    let kept = drive.base().join("set-aside/named-1/files/saves/slot");
    assert_eq!(std::fs::read(kept).unwrap(), b"mine");
}

/// Two saves in play, the shared one and a build's own, a named set and a backup, each with bytes
/// of its own in its slot.
struct Scene {
    drive: Drive,
    settings: Settings,
    store: Saves,
    named: NamedSet,
    backup: Backup,
    zip: PathBuf,
}

const EVERY_SLOT: [&[u8]; 4] = [b"in play", b"own", b"named", b"backed up"];

fn scene() -> Scene {
    let drive = Drive::new();
    let slot = drive.shared().join("saves/slot");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    super::super::harness::write(&slot, b"own");
    super::super::harness::write(&slot.with_file_name("slot2"), b"second");
    store.separate().unwrap();
    super::super::harness::write(&slot, b"named");
    let named = store.copy(Source::Shared, Some("Named")).unwrap();
    let zip = drive.scratch().join("set.zip");
    super::super::harness::write(&zip, b"older");
    store
        .export(Source::Shared, &zip, seen(&zip).as_ref())
        .unwrap();
    super::super::harness::write(&slot, b"backed up");
    let backup = store.backup(&drive.official(), Kind::Manual).unwrap();
    super::super::harness::write(&slot, b"in play");
    Scene {
        drive,
        settings: state.settings().clone(),
        store,
        named,
        backup: backup.unwrap(),
        zip,
    }
}

/// Whether some file below the data folder, wherever it is, holds these bytes.
fn is_kept(data: &Path, bytes: &[u8]) -> bool {
    tree(data)
        .values()
        .any(|file| file.as_deref() == Some(bytes))
}

/// Everything a person does next: a look, a start that protects the saves first, a backup and
/// another operation on the sets.
fn goes_on(drive: &Drive, at: impl std::fmt::Display) {
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    store
        .inspect()
        .unwrap_or_else(|error| panic!("{at}: the look: {error:?}"));
    drop(
        store
            .before(&super::Build::official("r3"), false)
            .unwrap_or_else(|error| panic!("{at}: the start: {error:?}")),
    );
    store
        .backup(&drive.official(), Kind::Manual)
        .unwrap_or_else(|error| panic!("{at}: the backup: {error:?}"));
    let copy = store
        .copy(Source::Shared, None)
        .unwrap_or_else(|error| panic!("{at}: the copy: {error:?}"));
    store
        .delete_named(&copy)
        .unwrap_or_else(|error| panic!("{at}: the delete: {error:?}"));
}

type Act = fn(&Scene) -> SetResult<()>;

/// Every operation, with the bytes of the slot a delete is asked for.
const ACTS: [(&str, Option<&[u8]>, Act); 8] = [
    ("move", None, |scene| {
        let build = scene.drive.official();
        scene
            .store
            .move_named(&scene.named, Destination::Shared, &build)
    }),
    ("copy", None, |scene| {
        scene.store.copy(Source::Shared, None).map(drop)
    }),
    ("rename", None, |scene| {
        scene.store.rename(&scene.named, "Renamed").map(drop)
    }),
    ("delete named", Some(b"named"), |scene| {
        scene.store.delete_named(&scene.named)
    }),
    ("delete own", Some(b"own"), |scene| {
        let mut settings = scene.settings.clone();
        scene
            .store
            .delete_own_set(&scene.drive.official(), &mut settings)
    }),
    ("delete backup", Some(b"backed up"), |scene| {
        scene.store.delete_backup(&scene.backup)
    }),
    ("export", None, |scene| {
        let agreed = seen(&scene.zip);
        scene
            .store
            .export(Source::Shared, &scene.zip, agreed.as_ref())
    }),
    ("import", None, |scene| {
        scene.store.import(&scene.zip, None).map(drop)
    }),
];

/// A delete killed between two files is finished at the next look, and costs no other save. Takes
/// over a second on Windows, where each step on the disk opens every folder above it again.
#[test]
fn a_delete_killed_once_it_has_begun_ends_at_the_next_look() {
    for (name, deleted, act) in ACTS {
        let Some(deleted) = deleted else { continue };
        let scene = scene();
        let result = killed(
            |step, path| Ok(step == Step::Removed && path.ends_with("saves/slot2")),
            || act(&scene),
        );
        assert!(result.is_none(), "{name}: ran to its end");
        let Scene { drive, store, .. } = scene;
        drop(store);
        let mut state = drive.open();
        drive.saves(&mut state).inspect().unwrap();
        assert!(no_working_left(&drive.base()), "{name}: work is left");
        assert!(!drive.base().join("set-aside").exists(), "{name}");
        for bytes in EVERY_SLOT {
            assert_eq!(
                is_kept(&drive.folders.data, bytes),
                bytes != deleted,
                "{name}: {:?}",
                String::from_utf8_lossy(bytes)
            );
        }
    }
}

/// A set as deep as a copy takes: a work folder puts folders of its own above it, and what a kill
/// leaves there is cleared all the same.
#[cfg(target_os = "linux")]
#[test]
fn the_deepest_set_killed_in_a_copy_or_a_restore_holds_up_no_look() {
    let drive = Drive::new();
    // `saves`, 62 folders and the file: 64 levels.
    let folder = drive.shared().join("saves").join("d/".repeat(62));
    super::super::harness::write(&folder.join("slot"), b"deep");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let backup = store.backup(&drive.official(), Kind::Manual).unwrap();
    let copied = killed(
        |step, path| Ok(step == Step::Create && path.ends_with("set-work/staged/record.json")),
        || store.copy(Source::Shared, None),
    );
    assert!(copied.is_none());
    store.inspect().unwrap();
    assert!(no_working_left(&drive.base()), "the copy");

    // With no saves there, a restore builds the folders above them too.
    std::fs::remove_dir_all(drive.folders.data.join("game")).unwrap();
    let restored = killed(
        |step, path| Ok(step == Step::Create && path.ends_with("staging/switch.json")),
        || store.restore(&backup.unwrap()),
    );
    assert!(restored.is_none());
    store.inspect().unwrap();
    assert!(no_working_left(&drive.base()), "the restore");
}

/// Every operation, killed at each of its steps: the next look, start, backup and operation go
/// on, and every save but the one a delete was asked for is still there. Takes over a second:
/// each operation is repeated once for each of its steps.
#[test]
#[cfg_attr(
    windows,
    ignore = "takes minutes there; each operation's own test stops it at its named steps"
)]
fn an_operation_killed_at_any_step_costs_no_save_and_holds_up_nothing() {
    for (name, deleted, act) in ACTS {
        let mut steps = 0;
        loop {
            let scene = scene();
            let before = std::fs::read(&scene.zip).unwrap();
            let last = Rc::new(Cell::new(Step::Read));
            let seen = Rc::clone(&last);
            let action = move |step, _: &Path| {
                seen.set(step);
                Ok(())
            };
            steps += 1;
            let done = stopped(steps, action, || act(&scene));
            if done.is_none() && matches!(last.get(), Step::Renamed | Step::Removed) {
                // The disk is as the kill before the next change leaves it.
                continue;
            }
            let at = format!("{name}, step {steps}");
            let Scene {
                drive, store, zip, ..
            } = scene;
            drop(store);
            goes_on(&drive, &at);
            assert!(no_working_left(&drive.base()), "{at}: work is left");
            assert!(!drive.base().join("set-aside").exists(), "{at}: set aside");
            for bytes in EVERY_SLOT {
                assert!(
                    deleted == Some(bytes) || is_kept(&drive.folders.data, bytes),
                    "{at}: {:?} is gone",
                    String::from_utf8_lossy(bytes)
                );
            }
            let left = std::fs::read_dir(drive.scratch()).unwrap().count();
            assert_eq!(left, 1, "{at}: a temporary is left beside the archive");
            let archive = std::fs::read(&zip).unwrap();
            if archive != before {
                let mut state = drive.open();
                let set = drive.saves(&mut state).import(&zip, None).unwrap();
                assert_eq!(
                    std::fs::read(set.contents().join("saves/slot")).unwrap(),
                    b"in play",
                    "{at}: the new archive"
                );
            }
            if let Some(result) = done {
                result.unwrap();
                break;
            }
        }
        assert!(steps > 6, "{name} ended after only {steps} runs");
    }
}

/// Another program puts an older save over the one a move brought into play, before the named set is
/// compared with it, before the set leaves its place and between two of its files, with the
/// launcher killed there or running on: the set's bytes are then in no other place, and stay. A set
/// no file of which has gone is in the list again. Takes over a second on Windows, where each step
/// on the disk opens every folder above it again.
#[test]
fn a_moved_set_stays_while_the_live_saves_do_not_hold_it() {
    const LISTED: &str = "named/1/files/saves";
    const ASIDE: &str = "set-aside/named-1/files/saves";
    const DELETING: &str = "set-work/deleting";
    // `slot2` goes first, then `slot`, each compared once more right before it goes.
    const FIRST: &str = "set-work/deleting/files/saves/slot2";
    for (step, place, kill, file, kept) in [
        (Step::Removed, "finished", true, "slot", LISTED),
        (Step::BeforeRename, DELETING, true, "slot", LISTED),
        (Step::Removed, FIRST, true, "slot", ASIDE),
        (Step::BeforeRename, DELETING, false, "slot", ASIDE),
        (Step::Removed, FIRST, false, "slot", ASIDE),
        (Step::BeforeRename, DELETING, false, "slot2", LISTED),
    ] {
        let at = format!("{file} at {step:?} {place}, killed {kill}");
        let drive = Drive::new();
        let saves = drive.shared().join("saves");
        for name in ["slot", "slot2"] {
            super::super::harness::write(&saves.join(name), b"named");
        }
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let named = store.copy(Source::Shared, None).unwrap();
        let slot = saves.join(file);
        super::super::harness::write(&slot, b"in play");
        let live = slot.clone();
        let written = Rc::new(Cell::new(false));
        let seen = Rc::clone(&written);
        let result = killed(
            move |now, path| {
                if now != step || !path.ends_with(place) || seen.replace(true) {
                    return Ok(false);
                }
                assert_eq!(std::fs::read(&live).unwrap(), b"named");
                std::fs::write(&live, b"cloud").unwrap();
                Ok(kill)
            },
            || store.move_named(&named, Destination::Shared, &drive.official()),
        );
        assert!(written.get(), "{at}: the hook did not fire");
        assert_eq!(result.is_none(), kill, "{at}");
        drop(store);
        drop(state);
        let mut state = drive.open();
        drive.saves(&mut state).inspect().unwrap();
        assert_eq!(std::fs::read(&slot).unwrap(), b"cloud", "{at}");
        let stays = std::fs::read(drive.base().join(kept).join(file));
        assert_eq!(stays.ok().as_deref(), Some(b"named".as_slice()), "{at}");
    }
}

/// Refuses `step` on everything at or below `held`, as while another program holds it.
fn holding(
    held: PathBuf,
    refused: Step,
) -> impl FnMut(Step, &Path) -> io::Result<()> + Clone + 'static {
    move |step, path| {
        if step == refused && path.starts_with(&held) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

#[test]
fn a_move_asks_for_what_it_removes_before_it_changes_anything() {
    let Scene {
        drive,
        store,
        named,
        ..
    } = scene();
    // On Windows a file held in the live saves refuses the move of their folder itself.
    let live = cfg!(target_os = "linux").then(|| drive.shared());
    let before = tree(&drive.folders.data);
    for contents in [Some(named.contents()), live.clone()].into_iter().flatten() {
        let blocked = make_unremovable(&contents);
        let error = store
            .move_named(&named, Destination::Shared, &drive.official())
            .unwrap_err();
        make_removable(&blocked);
        // The set in play is not the one whose card was pressed, so its refusal names it.
        let place = match &error {
            SetError::Saves(Error::Removal(_)) => None,
            SetError::InSet {
                folder,
                error: Error::Removal(_),
            } => Some(folder),
            other => panic!("{contents:?}: {other:?}"),
        };
        assert_eq!(place, live.as_ref().filter(|live| **live == contents));
        assert_eq!(tree(&drive.folders.data), before, "{contents:?}");
    }
}

#[test]
fn a_moved_set_held_during_its_removal_waits_and_holds_up_nothing() {
    let Scene {
        drive,
        store,
        named,
        ..
    } = scene();
    let deleting = drive.base().join("set-work/deleting");
    let held = holding(deleting.clone(), Step::Unlink);
    let result = during(held.clone(), || {
        store.move_named(&named, Destination::Shared, &drive.official())
    });
    let Err(SetError::Saves(error)) = result else {
        panic!("a removal that is still to come must be told: {result:?}");
    };
    assert_eq!(error.interrupted(), Some(Interrupted::Cleanup));
    drop(store);
    during(held, || goes_on(&drive, "while it is held"));
    assert!(deleting.join("record.json").is_file());
    goes_on(&drive, "once it is free");
    assert!(no_working_left(&drive.base()));
    assert_eq!(
        std::fs::read(drive.shared().join("saves/slot")).unwrap(),
        b"named"
    );
}

#[test]
fn a_held_rest_of_a_backup_holds_up_neither_the_next_backup_nor_a_restore() {
    let Scene {
        drive,
        store,
        backup,
        ..
    } = scene();
    let writing = drive.base().join("writing");
    let record = writing.join("record.json");
    let (result, reached) = run_stop(
        Box::new(move |step, path| step == Step::Create && path == record),
        || store.backup(&drive.official(), Kind::Manual),
    );
    assert!(reached);
    result.unwrap_err();
    let held = holding(writing.clone(), Step::Unlink);
    let mut refused = held.clone();
    let error = during(
        move |step, path| {
            let begun = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("switch-"));
            if step == Step::Renamed && begun {
                return Err(io::ErrorKind::StorageFull.into());
            }
            refused(step, path)
        },
        || store.restore(&backup),
    )
    .unwrap_err();
    assert_eq!(error.interrupted(), Some(Interrupted::RolledBack));
    drop(store);
    during(held, || goes_on(&drive, "while it is held"));
    assert!(writing.is_dir());
    goes_on(&drive, "once it is free");
    assert!(no_working_left(&drive.base()));
    assert_eq!(
        std::fs::read(drive.shared().join("saves/slot")).unwrap(),
        b"in play"
    );
}

#[test]
fn a_job_record_that_cannot_be_read_now_waits_for_the_next_look() {
    let Scene {
        drive,
        store,
        named,
        ..
    } = scene();
    let work = drive.base().join("set-work");
    let deleting = work.join("deleting");
    let (result, reached) = run_stop(
        Box::new(move |step, path| step == Step::Renamed && path == deleting),
        || store.delete_named(&named),
    );
    assert!(reached);
    result.unwrap_err();
    drop(store);
    let job = work.join("job.json");
    during(holding(job.clone(), Step::Read), || {
        goes_on(&drive, "while it is held");
    });
    assert!(job.is_file());
    goes_on(&drive, "once it is free");
    assert!(no_working_left(&drive.base()));
    assert!(!is_kept(&drive.folders.data, b"named"));
}

#[test]
fn an_export_that_fails_before_its_temporary_exists_clears_its_record_at_once() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let dir = drive.scratch();
    let dest = dir.join("export.zip");
    super::super::harness::write(&dest, b"older");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let watched = dir;
    let (result, reached) = run_stop(
        Box::new(move |step, path| {
            step == Step::Create
                && path.parent() == Some(watched.as_path())
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".sixstar-export-"))
        }),
        || store.export(Source::Shared, &dest, seen(&dest).as_ref()),
    );
    assert!(reached, "the create hook did not fire");
    assert!(result.is_err());
    assert!(
        work_gone(&drive),
        "the record of an export that wrote no temporary stays"
    );
    assert_eq!(std::fs::read(&dest).unwrap(), b"older");
}

#[test]
fn an_unusable_or_unreachable_export_temporary_never_fails_an_opening() {
    // A record whose path means nothing on this system is dropped at the next look.
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let work = drive.base().join("set-work");
    std::fs::create_dir_all(&work).unwrap();
    let job = super::Job {
        format: 1,
        title: drive.title(),
        op: super::Op::Export {
            temporary: std::path::PathBuf::from("nowhere/out.tmp"),
        },
    };
    store.disk.record(&work.join("job.json"), &job).unwrap();
    store.inspect().unwrap();
    assert!(work_gone(&drive));
    drop(store);
    drop(state);

    // A temporary in a folder that cannot be reached: the opening succeeds and leaves it.
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let root = drive.scratch();
    let holder = root.join("out");
    std::fs::create_dir_all(&holder).unwrap();
    let dest = holder.join("export.zip");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let watched = holder.clone();
    let (result, reached) = run_stop(
        Box::new(move |step, path| {
            step == Step::Read
                && path.parent() == Some(watched.as_path())
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".sixstar-export-"))
        }),
        || store.export(Source::Shared, &dest, seen(&dest).as_ref()),
    );
    assert!(reached, "the read-back hook did not fire");
    assert!(result.is_err());
    drop(store);
    drop(state);
    let moved = root.join("moved-away");
    std::fs::rename(&holder, &moved).unwrap();
    super::super::harness::write(&holder, b"a file now");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    store.inspect().unwrap();
    assert!(work_gone(&drive));
    let leftovers: Vec<_> = std::fs::read_dir(&moved)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with(".sixstar-export-"))
        .collect();
    assert_eq!(
        leftovers.len(),
        1,
        "the temporary was not left where it was"
    );
    drop(store);
    drop(state);

    // A temporary that cannot be removed: the opening succeeds and leaves it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let dir = drive.scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("export.zip");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let watched = dir.clone();
        let (result, reached) = run_stop(
            Box::new(move |step, path| {
                step == Step::Read
                    && path.parent() == Some(watched.as_path())
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(".sixstar-export-"))
            }),
            || store.export(Source::Shared, &dest, seen(&dest).as_ref()),
        );
        assert!(reached);
        assert!(result.is_err());
        drop(store);
        drop(state);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        store.inspect().unwrap();
        assert!(work_gone(&drive));
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().starts_with(".sixstar-export-"))
            .collect();
        assert_eq!(leftovers.len(), 1);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}
