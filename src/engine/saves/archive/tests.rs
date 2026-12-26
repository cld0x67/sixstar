use std::cell::Cell;
use std::fs;
use std::io::{self, Cursor, Write};
#[cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt;
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::super::harness::{Drive, seed, seen, temporaries, tree, work_gone, write};
#[cfg(target_os = "linux")]
use super::super::switch::tests::safety::stopped;
use super::super::{FileSeen, NamedSource, SetError, Source};
use super::{ArchiveError, save_file};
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
            store.export(Source::Shared, &dest, seen(&dest).as_ref())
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

/// What a file system has to give a file a name nobody took: a rename that refuses a taken one, on
/// Linux a second name, or neither.
const LACKING: &[&[Step]] = &[
    #[cfg(target_os = "linux")]
    &[],
    #[cfg(target_os = "linux")]
    &[Step::RenameNew],
    #[cfg(target_os = "linux")]
    &[Step::RenameNew, Step::LinkNew],
    #[cfg(windows)]
    &[],
    #[cfg(windows)]
    &[Step::RenameNew],
];

/// Answers `step` as a file system that lacks `lacking`.
fn offered(lacking: &[Step], step: Step) -> io::Result<()> {
    if lacking.contains(&step) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(())
}

/// Another program saves a file under the name the person chose, after the export's last look at
/// it. Whatever the drive's file system, the file stays and the export says that it is there.
#[test]
fn a_file_that_appears_right_before_an_export_takes_its_name_stays() {
    for lacking in LACKING {
        for appears in [true, false] {
            let at = format!("without {lacking:?}, appears {appears}");
            let drive = Drive::new();
            seed(&drive.shared(), b"one");
            let scratch = dest_parent(&drive);
            let dest = scratch.join("export.zip");
            let mut state = drive.open();
            let store = drive.saves(&mut state);
            let watched = dest.clone();
            let result = during(
                move |step, path| {
                    if appears && step == Step::BeforeRename && path == watched {
                        fs::write(path, b"another program's")?;
                    }
                    offered(lacking, step)
                },
                || store.export(Source::Shared, &dest, None),
            );
            let bytes = fs::read(&dest).unwrap();
            if appears {
                assert!(
                    matches!(&result, Err(SetError::DestinationExists { path, .. }) if *path == dest),
                    "{at}: {result:?}"
                );
                assert_eq!(bytes, b"another program's", "{at}");
            } else {
                result.unwrap_or_else(|error| panic!("{at}: {error:?}"));
                zip::ZipArchive::new(Cursor::new(bytes)).expect("a complete zip");
            }
            assert_eq!(temporaries(&scratch), Vec::<PathBuf>::new(), "{at}");
            assert!(work_gone(&drive), "{at}");
        }
    }
}

/// The file at the chosen name when the person was asked is the one they agreed to lose. One that
/// is written while the export works stays.
#[test]
fn a_file_written_while_an_export_works_is_not_the_one_agreed_to() {
    let drive = Drive::new();
    seed(&drive.shared(), b"one");
    let scratch = dest_parent(&drive);
    let dest = scratch.join("export.zip");
    write(&dest, b"older");
    let agreed = seen(&dest);
    let mut state = drive.open();
    let store = drive.saves(&mut state);
    let written = dest.clone();
    let result = during(
        move |step, path| {
            let temporary = path.extension().is_some_and(|extension| extension == "tmp");
            if step == Step::Read && temporary {
                fs::write(&written, b"newer")?;
            }
            Ok(())
        },
        || store.export(Source::Shared, &dest, agreed.as_ref()),
    );
    assert!(
        matches!(result, Err(SetError::DestinationExists { .. })),
        "{result:?}"
    );
    assert_eq!(fs::read(&dest).unwrap(), b"newer");
    assert_eq!(temporaries(&scratch), Vec::<PathBuf>::new());
}

/// A window of the desktop asked about the file that lay there when it opened, and about no later
/// one.
#[test]
fn a_window_asked_about_no_file_that_came_after_it_opened() {
    let scratch = tempfile::tempdir().unwrap();
    let dest = fs::canonicalize(scratch.path()).unwrap().join("export.zip");
    let now = SystemTime::now();
    let later = now + Duration::from_secs(60);
    assert_eq!(FileSeen::since_before(&dest, later), None);
    write(&dest, b"a file");
    assert_eq!(FileSeen::since_before(&dest, now), None);
    assert_eq!(FileSeen::since_before(&dest, later), seen(&dest));
    // Of a file system that is not known to tell when a file came to its name, as FAT and network
    // drives are not, no window can have asked.
    #[cfg(target_os = "linux")]
    {
        let elsewhere = Path::new("/proc/version");
        assert_ne!(seen(elsewhere), None);
        assert_eq!(FileSeen::since_before(elsewhere, later), None);
    }
}

/// Another program moves an older file to the chosen name while the window is open. The move keeps
/// when the file was made and written: only the file system's own time of a change tells of it.
#[test]
fn a_window_asked_about_no_older_file_that_was_moved_there_since() {
    let scratch = tempfile::tempdir().unwrap();
    let folder = fs::canonicalize(scratch.path()).unwrap();
    let [older, dest] = ["older.zip", "export.zip"].map(|name| folder.join(name));
    write(&older, b"another program's");
    let long_ago = UNIX_EPOCH + Duration::from_hours(400_000);
    let times = fs::FileTimes::new().set_modified(long_ago);
    #[cfg(windows)]
    let times = std::os::windows::fs::FileTimesExt::set_created(times, long_ago);
    let file = fs::File::options().write(true).open(&older).unwrap();
    file.set_times(times).unwrap();
    drop(file);
    // The new times are a change too, which the move has to be told apart from.
    let touched = SystemTime::now();
    std::thread::sleep(Duration::from_millis(200));
    let opened = SystemTime::now();
    fs::rename(&older, &dest).unwrap();
    assert_eq!(FileSeen::since_before(&dest, opened), None);
    let arrived = seen(&dest).unwrap().arrived().expect("the time of a move");
    assert!(arrived > touched + Duration::from_millis(100));
}

/// A report or a settings file goes the way of an export: over the file the person agreed to lose,
/// as it was then, and over no other, whenever that one came.
#[test]
fn a_saved_file_replaces_the_one_agreed_to_and_no_other() {
    for (lies, agrees, comes, is_saved) in [
        (false, false, None, true),
        (true, true, None, true),
        (true, false, None, false),
        // While the new file is written, and right before it gets its name.
        (true, true, Some(Step::Create), false),
        (false, false, Some(Step::BeforeRename), false),
    ] {
        let at = format!("lies {lies}, agrees {agrees}, comes {comes:?}");
        let scratch = tempfile::tempdir().unwrap();
        let folder = fs::canonicalize(scratch.path()).unwrap();
        let dest = folder.join("report.zip");
        if lies {
            write(&dest, b"theirs");
        }
        let agreed = seen(&dest).filter(|_| agrees);
        let chosen = dest.clone();
        let other = during(
            move |step, _| {
                if Some(step) == comes {
                    fs::write(&chosen, b"another one")?;
                }
                Ok(())
            },
            || save_file(&dest, b"the report", agreed.as_ref()),
        )
        .unwrap();
        let kept: &[u8] = match (is_saved, comes) {
            (true, _) => b"the report",
            (false, None) => b"theirs",
            (false, Some(_)) => b"another one",
        };
        assert_eq!(fs::read(&dest).unwrap(), kept, "{at}");
        assert_eq!(other, if is_saved { None } else { seen(&dest) }, "{at}");
        assert_eq!(temporaries(&folder), Vec::<PathBuf>::new(), "{at}");
    }
}

/// On a file system without a rename that refuses a taken name, a saved file whose first name could
/// not be taken away is still one that can be saved over: the next look takes that name away. The
/// name somebody else gave a file stays, and so does another file that is still being written.
#[cfg(target_os = "linux")]
#[test]
fn a_saved_file_loses_the_name_it_was_written_under_and_no_other() {
    let scratch = tempfile::tempdir().unwrap();
    let folder = fs::canonicalize(scratch.path()).unwrap();
    let [dest, theirs, copy, unfinished] = [
        "report.zip",
        "theirs.zip",
        "their copy.zip",
        ".sixstar-export-1-1-0.tmp",
    ]
    .map(|name| folder.join(name));
    write(&unfinished, b"another report");
    let first = during(
        |step, _| offered(&[Step::RenameNew, Step::Unlink], step),
        || save_file(&dest, b"the report", None),
    );
    assert_eq!(first.unwrap(), None);
    assert_eq!(temporaries(&folder).len(), 2, "the first name went");

    let asked = save_file(&dest, b"the next report", None).unwrap();
    assert_eq!(temporaries(&folder), [unfinished]);
    assert_eq!(fs::read(&dest).unwrap(), b"the report");
    let next = save_file(&dest, b"the next report", asked.as_ref()).unwrap();
    assert_eq!(next, None);
    assert_eq!(fs::read(&dest).unwrap(), b"the next report");

    write(&theirs, b"theirs");
    fs::hard_link(&theirs, &copy).unwrap();
    let refused = save_file(&theirs, b"the report", None).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(fs::read(&theirs).unwrap(), b"theirs");
    assert_eq!(fs::read(&copy).unwrap(), b"theirs");
    // The picked name itself stays, even one of the kind SixStar writes under.
    let picked = folder.join(".sixstar-export-2-2-0.tmp");
    fs::rename(&copy, &picked).unwrap();
    save_file(&picked, b"the report", None).unwrap_err();
    assert_eq!(fs::read(&picked).unwrap(), b"theirs");
}

/// A virus scanner that holds the new file for longer than the save waits leaves the saved one a
/// single name, so that it can be saved over. Takes a second: the save waits that long for it.
#[cfg(windows)]
#[test]
fn a_saved_file_has_one_name_while_another_program_holds_what_was_written() {
    let scratch = tempfile::tempdir().unwrap();
    let folder = fs::canonicalize(scratch.path()).unwrap();
    let dest = folder.join("report.zip");
    let scanner = Rc::new(Cell::new(None));
    let (opens, written) = (Rc::clone(&scanner), folder);
    let first = during(
        move |step, _| {
            if step == Step::BeforeRename {
                let [path] = <[PathBuf; 1]>::try_from(temporaries(&written)).expect("its file");
                // It lets others read, and neither write, move nor delete.
                let file = fs::File::options().read(true).share_mode(1).open(path)?;
                opens.set(Some(file));
            }
            Ok(())
        },
        || save_file(&dest, b"the report", None),
    );
    assert_eq!(first.unwrap(), None);
    let next = save_file(&dest, b"the next report", seen(&dest).as_ref()).unwrap();
    assert_eq!(next, None);
    assert_eq!(fs::read(&dest).unwrap(), b"the next report");
    assert!(scanner.take().is_some(), "nothing held the file");
}

/// A report in a folder that people share can be read by them, as any program's file there, and an
/// export of saves by its person alone. Both go for the copy too that a drive without another way
/// takes.
#[cfg(target_os = "linux")]
#[test]
fn a_saved_file_has_the_rights_of_any_new_one_and_an_export_is_the_persons_alone() {
    let rights = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    for &lacking in LACKING {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let folder = dest_parent(&drive);
        let [others, report, export] =
            ["others.txt", "report.zip", "export.zip"].map(|name| folder.join(name));
        write(&others, b"any program's");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        during(
            move |step, _| offered(lacking, step),
            || {
                assert_eq!(save_file(&report, b"the report", None).unwrap(), None);
                store.export(Source::Shared, &export, None).unwrap();
            },
        );
        assert_eq!(rights(&report), rights(&others), "without {lacking:?}");
        assert_eq!(rights(&export), 0o600, "without {lacking:?}");
    }
}

/// A copy to the chosen name that fails, as on a full drive, takes away what it began there, and
/// not the file another program put in its place meanwhile.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_copy_takes_away_its_own_file_alone() {
    for theirs in [None, Some(b"another program's".to_vec())] {
        let drive = Drive::new();
        seed(&drive.shared(), b"one");
        let scratch = dest_parent(&drive);
        let dest = scratch.join("export.zip");
        let mut state = drive.open();
        let store = drive.saves(&mut state);
        let other = theirs.clone();
        let result = during(
            move |step, path| {
                if step == Step::Copying {
                    if let Some(bytes) = &other {
                        let new = path.with_extension("new");
                        fs::write(&new, bytes)?;
                        fs::rename(new, path)?;
                    }
                    return Err(io::ErrorKind::StorageFull.into());
                }
                offered(&[Step::RenameNew, Step::LinkNew], step)
            },
            || store.export(Source::Shared, &dest, None),
        );
        assert!(
            matches!(&result, Err(SetError::Saves(_))),
            "{theirs:?}: {result:?}"
        );
        assert_eq!(fs::read(&dest).ok(), theirs);
    }
}

/// An export killed at any step, on every kind of file system: at the next look nothing of it is
/// left but the finished archive or, from the copy where the file system has no other way, an
/// empty file. An archive that was whole when it was killed stays, and so does another program's
/// file under the chosen name, whatever it holds. Takes over a second: the export is repeated once
/// for each of its steps.
#[cfg(target_os = "linux")]
#[test]
fn an_export_killed_at_any_step_leaves_no_cut_archive_and_takes_no_file() {
    for lacking in LACKING {
        for (cut, theirs) in [(false, false), (true, false), (true, true)] {
            for stop in 1.. {
                let at = format!("without {lacking:?}, cut {cut}, theirs {theirs}, step {stop}");
                let drive = Drive::new();
                seed(&drive.shared(), b"one");
                let scratch = dest_parent(&drive);
                let dest = scratch.join("export.zip");
                let mut state = drive.open();
                let store = drive.saves(&mut state);
                let (folder, chosen) = (scratch.clone(), dest.clone());
                let done = stopped(
                    stop,
                    move |step, _| {
                        if cut && step == Step::Copying {
                            let [temporary] = <[PathBuf; 1]>::try_from(temporaries(&folder))
                                .expect("the finished archive");
                            let whole = fs::read(temporary)?;
                            fs::write(&chosen, &whole[..whole.len() / 2])?;
                        }
                        offered(lacking, step)
                    },
                    || store.export(Source::Shared, &dest, None),
                );
                let ended = done.is_some();
                let replaced = theirs && !ended && dest.exists();
                if replaced {
                    fs::write(&dest, b"PKanother program's").unwrap();
                }
                let kept = fs::read(&dest)
                    .ok()
                    .filter(|bytes| replaced || zip::ZipArchive::new(Cursor::new(bytes)).is_ok());
                drop(store);
                drop(state);
                let mut state = drive.open();
                drive.saves(&mut state).inspect().unwrap();
                assert!(work_gone(&drive), "{at}: work remains");
                assert_eq!(temporaries(&scratch), Vec::<PathBuf>::new(), "{at}");
                match fs::read(&dest) {
                    found if kept.is_some() => {
                        let found = found.unwrap_or_else(|error| panic!("{at}: {error}"));
                        assert!(Some(found) == kept, "{at}: the file changed");
                    }
                    Ok(bytes) if bytes.is_empty() => {
                        assert!(!ended && lacking.len() == 2, "{at}: an empty file");
                    }
                    Ok(bytes) => {
                        zip::ZipArchive::new(Cursor::new(bytes))
                            .unwrap_or_else(|error| panic!("{at}: a cut archive: {error}"));
                    }
                    Err(error) => {
                        assert_eq!(error.kind(), io::ErrorKind::NotFound, "{at}");
                        assert!(!ended, "{at}: no archive");
                    }
                }
                if let Some(result) = done {
                    result.unwrap();
                    break;
                }
            }
        }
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
    let agreed = seen(&dest);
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
        || store.export(Source::Shared, &dest, agreed.as_ref()),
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
