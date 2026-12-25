use std::cell::Cell;
use std::fs;
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::super::harness::{Drive, seed, tree, work_gone, write};
use super::super::{NamedSource, SetError, Source};
use super::ArchiveError;
use crate::engine::saves::{Step, during};
use zip::write::SimpleFileOptions;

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

fn dest_parent(drive: &Drive) -> PathBuf {
    let scratch = drive.scratch();
    fs::create_dir_all(&scratch).unwrap();
    scratch
}

fn export_stops(drive: &Drive, dest: &Path) -> Vec<StopCase> {
    let base = drive.base();
    let store = drive.folders.data.join("save-store");
    let work = base.join("set-work");
    let parent = dest.parent().unwrap().to_owned();
    let is_temp = move |path: &Path| {
        path.parent() == Some(parent.as_path())
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".sixstar-export-"))
    };
    vec![
        same("read source", Step::Read, drive.shared().join("saves/slot")),
        same("create store", Step::Create, store),
        same("create base", Step::Create, base),
        same("create work", Step::Create, work.clone()),
        same("create job", Step::Create, work.join("job.json")),
        (
            "create temp",
            Box::new({
                let is_temp = is_temp.clone();
                move |step, path| step == Step::Create && is_temp(path)
            }),
        ),
        (
            "read temp",
            Box::new({
                let is_temp = is_temp.clone();
                move |step, path| step == Step::Read && is_temp(path)
            }),
        ),
        same(
            "before rename destination",
            Step::BeforeRename,
            dest.to_owned(),
        ),
        same("after rename destination", Step::Renamed, dest.to_owned()),
        same("unlink job", Step::Unlink, work.join("job.json")),
        same("removed job", Step::Removed, work.join("job.json")),
    ]
}

#[test]
fn export_stops_at_every_step_and_the_next_opening_removes_its_temporary() {
    let count = {
        let drive = Drive::new();
        let scratch = dest_parent(&drive);
        export_stops(&drive, &scratch.join("export.zip")).len()
    };
    for index in 0..count {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let expected = tree(&drive.shared());
        let scratch = dest_parent(&drive);
        let dest = scratch.join("export.zip");
        write(&dest, b"older");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let (name, mut predicate) = export_stops(&drive, &dest).into_iter().nth(index).unwrap();
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            store.export(Source::Shared, &dest, true)
        });
        assert!(reached, "{name}: the hook did not fire");
        assert!(result.is_err(), "{name}: a stop must not report success");
        let committed = matches!(
            name,
            "after rename destination" | "unlink job" | "removed job"
        );
        let after_stop = fs::read(&dest).unwrap();
        if committed {
            assert_ne!(after_stop, b"older", "{name}");
            zip::ZipArchive::new(Cursor::new(after_stop.clone())).expect("a complete zip");
        } else {
            assert_eq!(after_stop, b"older", "{name}: the old file changed");
        }
        drop(store);
        drop(state);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let inventory = store.inspect().unwrap();
        assert!(work_gone(&drive), "{name}: work remains");
        assert!(inventory.named.is_empty(), "{name}");
        assert_eq!(tree(&drive.shared()), expected, "{name}: source changed");
        let leftovers: Vec<_> = fs::read_dir(&scratch)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().starts_with(".sixstar-export-"))
            .collect();
        assert!(leftovers.is_empty(), "{name}: temporary left {leftovers:?}");
        assert_eq!(fs::read(&dest).unwrap(), after_stop, "{name}: destination");
    }
}

#[test]
fn export_verifies_the_written_zip_and_leaves_an_older_file_untouched() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let scratch = dest_parent(&drive);
    let dest = scratch.join("export.zip");
    write(&dest, b"older");
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let parent = scratch.clone();
    let hit = Rc::new(Cell::new(false));
    let seen = Rc::clone(&hit);
    let result = during(
        move |step, path| {
            let temp = path.parent() == Some(parent.as_path())
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".sixstar-export-"));
            if step == Step::Read && temp && !seen.replace(true) {
                let len = fs::metadata(path)?.len();
                fs::write(path, vec![0_u8; usize::try_from(len).unwrap()])?;
            }
            Ok(())
        },
        || store.export(Source::Shared, &dest, true),
    );
    assert!(hit.get(), "the read-back hook did not fire");
    assert!(
        matches!(result, Err(SetError::Archive(ArchiveError::Corrupt))),
        "a damaged temporary must fail read-back: {result:?}"
    );
    assert_eq!(fs::read(&dest).unwrap(), b"older");
    drop(store);
    drop(state);
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    store.inspect().unwrap();
    assert!(work_gone(&drive));
    assert_eq!(fs::read(&dest).unwrap(), b"older");
    let leftovers: Vec<_> = fs::read_dir(&scratch)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with(".sixstar-export-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

fn zip_file(path: &Path, entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    let bytes = writer.finish().unwrap().into_inner();
    write(path, &bytes);
    bytes
}

fn import_stops(drive: &Drive, zip: &Path) -> Vec<StopCase> {
    let base = drive.base();
    let store = drive.folders.data.join("save-store");
    let work = base.join("set-work");
    let staged = work.join("staged");
    let named = base.join("named");
    let target = named.join("1");
    vec![
        same("read source", Step::Read, zip.to_owned()),
        same("create store", Step::Create, store),
        same("create base", Step::Create, base),
        same("create work", Step::Create, work.clone()),
        same("create job", Step::Create, work.join("job.json")),
        same("create staged", Step::Create, staged.clone()),
        same("create files", Step::Create, staged.join("files")),
        same("create slot", Step::Create, staged.join("files/saves/slot")),
        same("create job next", Step::Create, work.join("job.next")),
        same("read job next", Step::Read, work.join("job.next")),
        (
            "before job replace",
            Box::new({
                let path = work.join("job.json");
                move |step, at| step == Step::BeforeRename && at == path
            }),
        ),
        (
            "after job replace",
            Box::new({
                let path = work.join("job.json");
                move |step, at| step == Step::Renamed && at == path
            }),
        ),
        same("create next", Step::Create, work.join("next.json")),
        same("read next", Step::Read, work.join("next.json")),
        same(
            "before counter",
            Step::BeforeRename,
            named.join("next.json"),
        ),
        same("after counter", Step::Renamed, named.join("next.json")),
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
        same(
            "read published file",
            Step::Read,
            target.join("files/saves/slot"),
        ),
        same("unlink job", Step::Unlink, work.join("job.json")),
        same("removed job", Step::Removed, work.join("job.json")),
    ]
}

#[test]
fn import_stops_at_every_step_and_reopens_whole_or_absent() {
    let drive = Drive::new();
    let scratch = dest_parent(&drive);
    let zip = scratch.join("set.zip");
    let original = zip_file(
        &zip,
        &[
            ("0000A1B2/saves/slot", b"one"),
            ("0000A1B2/storage/extra", b"two"),
        ],
    );
    let count = import_stops(&drive, &zip).len();
    for index in 0..count {
        let drive = Drive::new();
        seed(&drive.shared(), b"old");
        let scratch = dest_parent(&drive);
        let zip = scratch.join("set.zip");
        write(&zip, &original);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let (name, mut predicate) = import_stops(&drive, &zip).into_iter().nth(index).unwrap();
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            store.import(&zip, Some("Imported"))
        });
        assert!(reached, "{name}: the hook did not fire");
        assert!(result.is_err(), "{name}: a stop must not report success");
        drop(store);
        drop(state);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let inventory = store.inspect().unwrap();
        assert!(work_gone(&drive), "{name}: work remains");
        assert!(inventory.named.len() <= 1, "{name}");
        let created = matches!(
            name,
            "after publish"
                | "read published record"
                | "read published file"
                | "unlink job"
                | "removed job"
        );
        if created {
            let set = inventory.named.first().expect("the published set");
            assert_eq!(set.name, "Imported", "{name}");
            assert_eq!(set.source, NamedSource::Import, "{name}");
            assert_eq!(
                fs::read(set.contents().join("saves/slot")).unwrap(),
                b"one",
                "{name}"
            );
            assert_eq!(
                fs::read(set.contents().join("storage/extra")).unwrap(),
                b"two",
                "{name}"
            );
            set.verify(&store.disk, store.id()).unwrap();
        } else {
            assert!(inventory.named.is_empty(), "{name}");
        }
        assert_eq!(fs::read(&zip).unwrap(), original, "{name}: source changed");
        // The store accepts the next import at once after any stop.
        let again = store.import(&zip, Some("Again")).unwrap();
        assert_eq!(
            fs::read(again.contents().join("saves/slot")).unwrap(),
            b"one",
            "{name}"
        );
    }
}

#[test]
fn import_from_a_folder_stops_at_its_extraction_steps() {
    let scratch_dir = tempfile::tempdir().unwrap();
    let scratch = fs::canonicalize(scratch_dir.path()).unwrap();
    #[cfg(windows)]
    let scratch = crate::engine::state::without_verbatim(scratch);
    let source = scratch.join("0000A1B2");
    write(&source.join("saves/slot"), b"one");
    write(&source.join("storage/extra"), b"two");
    let expected = tree(&source);
    for index in 0..6 {
        let drive = Drive::new();
        seed(&drive.shared(), b"old");
        let base = drive.base();
        let work = base.join("set-work");
        let staged = work.join("staged");
        let named = base.join("named");
        let source = source.clone();
        let cases: Vec<StopCase> = vec![
            same(
                "create store",
                Step::Create,
                drive.folders.data.join("save-store"),
            ),
            same("create base", Step::Create, base),
            same("create files", Step::Create, staged.join("files")),
            same("read source file", Step::Read, source.join("saves/slot")),
            same("create slot", Step::Create, staged.join("files/saves/slot")),
            same("before publish", Step::BeforeRename, named.join("1")),
        ];
        let (name, mut predicate) = cases.into_iter().nth(index).unwrap();
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let (result, reached) = run_stop(Box::new(move |step, path| predicate(step, path)), || {
            store.import(&source, Some("Folder"))
        });
        assert!(reached, "{name}: the hook did not fire");
        assert!(result.is_err(), "{name}: a stop must not report success");
        drop(store);
        drop(state);
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let inventory = store.inspect().unwrap();
        assert!(work_gone(&drive), "{name}: work remains");
        assert!(inventory.named.len() <= 1, "{name}");
        assert_eq!(tree(&source), expected, "{name}: source changed");
        let again = store.import(&source, Some("Again")).unwrap();
        assert_eq!(
            fs::read(again.contents().join("saves/slot")).unwrap(),
            b"one",
            "{name}"
        );
    }
}

#[cfg(windows)]
#[test]
fn a_drive_root_is_read_as_its_own_folder() {
    assert!(matches!(
        super::open_source(Path::new(r"C:\")),
        Ok(super::SourceRead::Folder { leaf: None, .. })
    ));
}
