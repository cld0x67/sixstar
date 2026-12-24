use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::super::harness::{Drive, seed, tree, work_gone};
use super::super::{Destination, Error, Kind, NamedSource, SetError, Source};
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
        match first_left {
            Some(set) => {
                assert_eq!(set.name, "First", "{name}");
                assert_eq!(tree(&set.contents()), expected, "{name}");
                set.verify(&store.disk, store.id()).unwrap();
            }
            None => {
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
            base.join("ended/larp.json"),
        ),
        same(
            "read ended record",
            Step::Read,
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
        if title.exists() {
            assert_eq!(inventory.stored, [String::new()], "{name}");
            assert_eq!(tree(&title), expected, "{name}: contents");
        } else {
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
    let on_disk = crate::engine::state::Settings::load(&drive.folders.config).settings;
    assert!(on_disk.uses_private_saves(&drive.folders.data, drive.title()));
    // The next opening ends that choice from the store's own record and writes it.
    let state = drive.open();
    assert!(
        !state
            .settings()
            .uses_private_saves(&drive.folders.data, drive.title())
    );
    drop(state);
    let mut state = drive.open();
    assert!(
        !state
            .settings()
            .uses_private_saves(&drive.folders.data, drive.title())
    );
    let store = drive.saves(&mut state);
    assert!(!store.is_private());
    assert_eq!(store.title(), drive.shared());
    let inventory = store.inspect().unwrap();
    assert_eq!(inventory.stored, Vec::<String>::new());
    assert_eq!(inventory.backups, [backup]);
    assert_eq!(tree(&drive.shared()), shared);
    assert!(work_gone(&drive));
    assert!(!drive.base().join("ended").exists());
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
                let named = named.clone();
                move |step, path| step == Step::Unlink && path.starts_with(&named)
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
    for bad in ["", "a\nb", "a\rb", "a\tb"] {
        assert!(
            matches!(store.rename(&first, bad), Err(SetError::BadName)),
            "{bad:?}"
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
}

#[test]
fn delete_backup_stops_at_every_step_and_keeps_the_other_backup() {
    for index in 0..9 {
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
        let folder_name = folder
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap()
            .to_owned();
        let retired = drive.base().join("retired");
        let folder_slot = folder.join("files/saves/slot");
        let retired_slot = retired.join("files/saves/slot");
        let folder_record = folder.join("record.json");
        let retired_record = retired.join("record.json");
        let cases: Vec<StopCase> = vec![
            (
                "read record",
                Box::new({
                    let path = folder_record.clone();
                    move |step, at| step == Step::Read && at == path
                }),
            ),
            same("before rename retired", Step::BeforeRename, retired.clone()),
            same("after rename retired", Step::Renamed, retired.clone()),
            same("read retired record", Step::Read, retired_record.clone()),
            same("read retired slot", Step::Read, retired_slot.clone()),
            same("unlink retired slot", Step::Unlink, retired_slot.clone()),
            same("removed retired slot", Step::Removed, retired_slot),
            same("unlink record", Step::Unlink, retired_record.clone()),
            same("removed record", Step::Removed, retired_record),
        ];
        let (name, mut predicate) = cases.into_iter().nth(index).unwrap();
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            store.delete_backup(&first)
        });
        assert!(reached, "{name}: the hook did not fire");
        let listed = store
            .inspect()
            .unwrap()
            .backups
            .iter()
            .any(|row| row.identity() == first.identity());
        drop(result);
        drop(store);
        drop(state);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let inventory = store.inspect().unwrap();
        assert!(!retired.exists(), "{name}: retired remains");
        let other = inventory
            .backups
            .iter()
            .find(|row| row.identity() == second.identity())
            .expect("the other backup");
        other.verify(&store.disk).unwrap();
        assert_eq!(tree(&drive.shared()), shared, "{name}: shared changed");
        if matches!(name, "read record" | "before rename retired") {
            assert!(listed, "{name}: the backup left the list");
            assert!(
                inventory
                    .backups
                    .iter()
                    .any(|row| row.identity() == first.identity())
            );
            assert!(folder_slot.exists(), "{name}");
            assert!(folder_record.exists(), "{name}");
            first.verify(&store.disk).unwrap();
        } else {
            assert!(
                inventory
                    .backups
                    .iter()
                    .all(|row| row.identity() != first.identity()),
                "{name}: the backup is still listed"
            );
            assert!(!folder_slot.exists(), "{name}");
            assert!(!folder_record.exists(), "{name}");
        }
        for row in &inventory.backups {
            row.verify(&store.disk).unwrap();
        }
        if matches!(name, "read retired record" | "read retired slot") {
            let aside = drive.base().join("set-aside").join(&folder_name);
            assert!(aside.join("record.json").is_file(), "{name}");
            assert!(aside.join("files/saves/slot").is_file(), "{name}");
        }
    }
}
