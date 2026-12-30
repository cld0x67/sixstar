mod foreign;
mod recovery;
#[cfg(windows)]
mod windows;

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{Build, Folders, Kind, Saves, open};
use crate::engine::find::CONFIG_FILE;
use crate::engine::saves::{Error, Interrupted};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Read,
    Create,
    BeforeRename,
    Renamed,
    Unlink,
    Removed,
    /// A new file is there and holds nothing of what is copied into it yet.
    Copying,
    /// A refusal here plays a file system without a rename that refuses a taken name.
    RenameNew,
    /// A refusal here plays a file system that gives no file a second name.
    #[cfg(target_os = "linux")]
    LinkNew,
    #[cfg(windows)]
    InUse,
}

type Hook = Box<dyn FnMut(Step, &Path) -> io::Result<()>>;

thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

#[cfg(target_os = "linux")]
struct Failure {
    step: Step,
    path: PathBuf,
    kind: io::ErrorKind,
    reached: std::sync::mpsc::Sender<()>,
}

#[cfg(target_os = "linux")]
static FAILURES: std::sync::Mutex<Vec<Failure>> = std::sync::Mutex::new(Vec::new());

#[cfg(target_os = "linux")]
pub(crate) fn fail_at(
    step: Step,
    path: PathBuf,
    kind: io::ErrorKind,
) -> std::sync::mpsc::Receiver<()> {
    let (reached, receiver) = std::sync::mpsc::channel();
    FAILURES.lock().unwrap().push(Failure {
        step,
        path,
        kind,
        reached,
    });
    receiver
}

pub(crate) fn at(step: Step, path: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        let mut failures = FAILURES.lock().unwrap();
        if let Some(index) = failures
            .iter()
            .position(|fault| fault.step == step && fault.path == path)
        {
            let fault = failures.swap_remove(index);
            drop(failures);
            fault.reached.send(()).unwrap();
            return Err(fault.kind.into());
        }
    }
    HOOK.with_borrow_mut(|hook| match hook {
        Some(run) => run(step, path),
        None => Ok(()),
    })
}

pub(crate) fn during<T>(
    hook: impl FnMut(Step, &Path) -> io::Result<()> + 'static,
    run: impl FnOnce() -> T,
) -> T {
    HOOK.set(Some(Box::new(hook)));
    let result = run();
    HOOK.set(None);
    result
}

struct Stopped;

/// Runs `run` with `action` called at every step that changes the disk, every step but [`Step::Read`].
/// The `stop`-th step `action` lets through unwinds the call with no cleanup after it, as a killed
/// process leaves the disk; `None` says the run stopped there and `Some` holds its value.
pub(in crate::engine::saves) fn stopped<T>(
    stop: usize,
    mut action: impl FnMut(Step, &Path) -> io::Result<()> + 'static,
    run: impl FnOnce() -> T,
) -> Option<T> {
    let mut count = 0_usize;
    killed(
        move |step, path| {
            if step == Step::Read {
                return Ok(false);
            }
            action(step, path)?;
            count += 1;
            Ok(count == stop)
        },
        run,
    )
}

/// As [`stopped`], at the first step `here` answers `true` for.
pub(in crate::engine::saves) fn killed<T>(
    mut here: impl FnMut(Step, &Path) -> io::Result<bool> + 'static,
    run: impl FnOnce() -> T,
) -> Option<T> {
    let wrapped = move |step: Step, path: &Path| -> io::Result<()> {
        if here(step, path)? {
            std::panic::panic_any(Stopped);
        }
        Ok(())
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| during(wrapped, run)));
    HOOK.set(None);
    match outcome {
        Ok(value) => Some(value),
        Err(payload) if payload.is::<Stopped>() => None,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

struct Drive {
    folders: Folders,
    slot: PathBuf,
    _root: tempfile::TempDir,
}

impl Drive {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let game = root.path().join("game");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join(CONFIG_FILE), b"<Game/>").unwrap();
        fs::write(game.join("start.exe"), b"MZ").unwrap();
        let folders = Folders {
            config: root.path().join("config"),
            data: root.path().join("data"),
        };
        let store = open(&folders);
        let slot = store.title().join("saves/slot");
        fs::create_dir_all(slot.parent().unwrap()).unwrap();
        fs::write(&slot, b"wanted").unwrap();
        Self {
            folders,
            slot,
            _root: root,
        }
    }

    fn store(&self) -> Saves {
        open(&self.folders)
    }
}

fn receipts(store: &Saves) -> Vec<(Kind, Vec<u8>)> {
    store
        .list()
        .unwrap()
        .into_iter()
        .map(|row| {
            (
                row.kind,
                fs::read(row.contents().join("saves/slot")).unwrap(),
            )
        })
        .collect()
}

#[test]
fn restore_reports_the_durable_decision_even_if_sync_or_cleanup_fails() {
    use Step::{BeforeRename, Removed, Renamed, Unlink};
    for (step, target, committed) in [
        (BeforeRename, "00000000", false),
        (Renamed, "00000000", false),
        (BeforeRename, "verified-", false),
        (Renamed, "verified-", true),
        (BeforeRename, "backups", true),
        (Renamed, "backups", true),
        (BeforeRename, "retired", true),
        (Renamed, "retired", true),
        (Unlink, "retired", true),
        (Removed, "retired", true),
        (BeforeRename, "restored-", true),
        (Renamed, "restored-", true),
        (Unlink, "restored-", true),
        (Removed, "restored-", true),
        (BeforeRename, "finished", true),
        (Renamed, "finished", true),
        (Unlink, "finished", true),
        (Removed, "finished", true),
    ] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v1");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
        for (kind, value) in [
            (Kind::AfterGame, "last game"),
            (Kind::Manual, "oldest eligible"),
            (Kind::Manual, "second"),
            (Kind::Manual, "third"),
        ] {
            fs::write(&drive.slot, value).unwrap();
            store.backup(&build, kind).unwrap().unwrap();
        }
        fs::write(&drive.slot, b"current").unwrap();
        let before = store.list().unwrap();
        let fired = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = std::rc::Rc::clone(&fired);
        let result = during(
            move |event, path| {
                let matches = match target {
                    "verified-" | "restored-" => path
                        .file_name()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .starts_with(target),
                    "backups" => path.parent().unwrap().ends_with(target),
                    _ => path.ends_with(target),
                };
                if step == event && matches && !seen.replace(true) {
                    return Err(io::ErrorKind::StorageFull.into());
                }
                Ok(())
            },
            || store.restore(&chosen),
        );
        assert!(fired.get(), "{step:?} {target}");
        let error = result.unwrap_err();
        let expected = if committed {
            Interrupted::Cleanup
        } else {
            Interrupted::RolledBack
        };
        assert_eq!(error.interrupted(), Some(expected), "{step:?} {target}");
        let active = if committed { "wanted" } else { "current" };
        assert_eq!(fs::read(&drive.slot).unwrap(), active.as_bytes());
        drop(store);
        for _ in 0..2 {
            let reopened = drive.store();
            reopened.check().unwrap();
            assert_eq!(fs::read(&drive.slot).unwrap(), active.as_bytes());
            if committed {
                assert_eq!(
                    receipts(&reopened),
                    [
                        (Kind::Safety, b"current".to_vec()),
                        (Kind::Manual, b"third".to_vec()),
                        (Kind::Manual, b"second".to_vec()),
                        (Kind::AfterGame, b"last game".to_vec()),
                        (Kind::Manual, b"wanted".to_vec()),
                    ]
                );
                assert_eq!(reopened.list().unwrap()[4], chosen);
            } else {
                assert_eq!(reopened.list().unwrap(), before);
            }
        }
    }
}

#[test]
fn first_copy_keeps_shared_selected_and_never_leaves_an_empty_private_root() {
    for (step, target, committed) in [
        (Step::Create, "switch.json", false),
        (Step::Renamed, "switch-", false),
        (Step::Renamed, "sets", false),
        (Step::BeforeRename, "verified-", false),
        (Step::Renamed, "verified-", true),
        (Step::Renamed, "restored-", true),
        (Step::Removed, "finished", true),
        (Step::Removed, "restored-", true),
    ] {
        let drive = Drive::new();
        let store = drive.store();
        let sets = store.base().join("sets");
        let private = sets.join("larp/00000000/saves/slot");
        let fired = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = std::rc::Rc::clone(&fired);
        let result = during(
            move |event, path| {
                let name = path.file_name().unwrap().to_str().unwrap();
                if event == step && name.starts_with(target) && !seen.replace(true) {
                    return Err(io::ErrorKind::StorageFull.into());
                }
                Ok(())
            },
            || store.separate(),
        );
        assert!(fired.get(), "{step:?} {target}");
        let is_separate = result.is_ok_and(|own| own.is_private());
        assert_eq!(is_separate, committed, "{step:?} {target}");
        drop(store);
        for _ in 0..2 {
            let reopened = drive.store();
            let inventory = reopened.inspect().unwrap();
            assert!(!reopened.is_private());
            assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");
            assert_eq!(inventory.backups, []);
            if committed {
                assert_eq!(inventory.stored, [String::new()]);
                assert_eq!(fs::read(&private).unwrap(), b"wanted");
            } else {
                assert_eq!(inventory.stored, Vec::<String>::new());
                assert!(!sets.try_exists().unwrap());
            }
        }
        fs::write(&drive.slot, b"latest").unwrap();
        let own = drive.store().separate().unwrap();
        assert!(own.is_private());
        let expected = if committed { b"wanted" } else { b"latest" };
        assert_eq!(fs::read(private).unwrap(), expected);
        assert_eq!(fs::read(&drive.slot).unwrap(), b"latest");
    }
}

#[test]
fn title_or_progress_changed_during_protection_never_authorizes_a_start() {
    for change in ["title", "bytes", "absent", "same"] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v2");
        let config = store.game.join(CONFIG_FILE);
        let slot = drive.slot;
        let result = during(
            move |step, path| {
                if step == Step::Renamed && path.parent().unwrap().ends_with("backups") {
                    match change {
                        "title" => fs::write(&config, b"<Game><TitleId>3b</TitleId></Game>")?,
                        "bytes" => fs::write(&slot, b"latest")?,
                        "absent" => fs::remove_file(&slot)?,
                        _ => {}
                    }
                }
                Ok(())
            },
            || store.before(&build, false),
        );
        let rows = store.backups().unwrap();
        let [row] = rows.as_slice() else {
            panic!("exactly one pre-version copy must have been published");
        };
        assert_eq!(row.kind, Kind::BeforeVersion);
        assert_eq!(
            fs::read(row.contents().join("saves/slot")).unwrap(),
            b"wanted"
        );
        if change == "same" {
            drop(result.unwrap());
        } else {
            assert!(
                matches!(result, Err(Error::Changed)),
                "{change}: {result:?}"
            );
        }
        assert!(!store.played().try_exists().unwrap());
    }
}

#[test]
fn failed_readback_restores_bytes_or_the_entire_missing_suffix() {
    for absent in [false, true] {
        let drive = Drive::new();
        let store = drive.store();
        let build = Build::official("v2");
        let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
        let destination = if absent {
            fs::remove_dir_all(store.root()).unwrap();
            store.root()
        } else {
            fs::write(&drive.slot, b"current").unwrap();
            store.title()
        };
        let slot = drive.slot.clone();
        let fired = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = std::rc::Rc::clone(&fired);
        let error = during(
            move |step, path| {
                if step == Step::Renamed && path == destination && !seen.replace(true) {
                    fs::write(&slot, b"broken").unwrap();
                    assert_eq!(fs::read(&slot).unwrap(), b"broken");
                }
                Ok(())
            },
            || store.restore(&chosen),
        )
        .unwrap_err();
        assert!(fired.get());
        assert_eq!(error.interrupted(), Some(Interrupted::RolledBack));
        drop(store);
        for _ in 0..2 {
            let reopened = drive.store();
            assert_eq!(reopened.list().unwrap(), std::slice::from_ref(&chosen));
            if absent {
                assert!(!reopened.root().try_exists().unwrap());
            } else {
                assert_eq!(fs::read(&drive.slot).unwrap(), b"current");
            }
        }
    }
}

#[test]
fn pending_publication_blocks_the_next_write_until_the_safety_copy_is_safe() {
    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v2");
    let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
    fs::write(&drive.slot, b"current").unwrap();
    let fault = |step: Step, path: &Path| {
        if step == Step::BeforeRename && path.parent().unwrap().ends_with("backups") {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    };
    let error = during(fault, || store.restore(&chosen)).unwrap_err();
    assert_eq!(error.interrupted(), Some(Interrupted::Cleanup));
    drop(store);
    for _ in 0..2 {
        let reopened = drive.store();
        during(fault, || {
            for error in [
                reopened.inspect().unwrap_err(),
                reopened.check().unwrap_err(),
                reopened.before(&build, false).unwrap_err(),
                reopened.backup(&build, Kind::Manual).unwrap_err(),
                reopened.separate().unwrap_err(),
            ] {
                assert_eq!(error.interrupted(), Some(Interrupted::Cleanup));
            }
        });
        assert_eq!(fs::read(&drive.slot).unwrap(), b"wanted");
        let pending = fs::read_dir(reopened.base())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("verified-")
            })
            .unwrap();
        for old in ["old/saves/slot", "safety/files/saves/slot"] {
            assert_eq!(fs::read(pending.join(old)).unwrap(), b"current");
        }
    }
    let store = drive.store();
    store.before(&build, false).unwrap();
    assert_eq!(
        receipts(&store),
        [
            (Kind::BeforeVersion, b"wanted".to_vec()),
            (Kind::Safety, b"current".to_vec()),
            (Kind::Manual, b"wanted".to_vec()),
        ]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn an_ancestor_swap_at_the_system_call_cannot_redirect_reads_writes_or_cleanup() {
    use std::os::unix::fs::symlink;
    use std::rc::Rc;

    for step in [Step::Read, Step::Create, Step::BeforeRename, Step::Unlink] {
        for swap in [false, true] {
            let drive = Drive::new();
            let store = drive.store();
            let build = Build::official("v1");
            let base = store.base();
            let outside = drive.folders.data.with_file_name("outside");
            fs::create_dir_all(outside.join("saves")).unwrap();
            fs::write(outside.join("saves/slot"), b"secret").unwrap();
            let ancestor = match step {
                Step::Read => store.title(),
                Step::Create => base.join("writing/files"),
                Step::BeforeRename => base.join("backups"),
                Step::Unlink => {
                    let old = base.join("staging");
                    fs::create_dir_all(old.join("saves")).unwrap();
                    fs::write(old.join("saves/slot"), b"discard").unwrap();
                    old
                }
                Step::Renamed | Step::Removed | Step::Copying | Step::RenameNew | Step::LinkNew => {
                    unreachable!()
                }
            };
            let matched = Rc::new(std::cell::Cell::new(false));
            let seen = Rc::clone(&matched);
            let target = outside.clone();
            let displaced = ancestor.with_file_name("original");
            let original = ancestor.clone();
            let result = during(
                move |event, path| {
                    if event == step
                        && path.starts_with(&original)
                        && (step == Step::BeforeRename || path.ends_with("saves/slot"))
                        && !seen.replace(true)
                        && swap
                    {
                        fs::rename(&original, &displaced).unwrap();
                        symlink(&target, &original).unwrap();
                    }
                    Ok(())
                },
                || store.backup(&build, Kind::Manual),
            );
            assert!(matched.get(), "{step:?}");
            if swap {
                result.unwrap_err();
                assert_eq!(fs::read_link(&ancestor).unwrap(), outside);
                store.backup(&build, Kind::Manual).unwrap_err();
            } else {
                let row = result.unwrap().unwrap();
                assert_eq!(
                    fs::read(row.contents().join("saves/slot")).unwrap(),
                    b"wanted"
                );
                assert_eq!(store.list().unwrap(), [row]);
            }
            assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
            assert_eq!(fs::read_dir(outside.join("saves")).unwrap().count(), 1);
            assert_eq!(fs::read(outside.join("saves/slot")).unwrap(), b"secret");
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn replacing_the_game_lock_during_play_cannot_authorize_the_end_backup() {
    let drive = Drive::new();
    let store = drive.store();
    let session = store.before(&Build::official("v1"), true).unwrap();
    session.started().unwrap();
    let lock = store.data.path().join("game.lock");
    fs::rename(&lock, lock.with_extension("held")).unwrap();
    fs::write(&lock, b"other").unwrap();
    fs::write(&drive.slot, b"after").unwrap();
    session.ended().unwrap_err();
    assert_eq!(fs::read(&lock).unwrap(), b"other");
    drop(store);
    assert_eq!(
        receipts(&drive.store()),
        [(Kind::BeforeVersion, b"wanted".to_vec())]
    );
}

#[test]
fn a_changed_installed_directory_never_authorizes_rollback_or_cleanup() {
    let drive = Drive::new();
    let store = drive.store();
    let chosen = store
        .backup(&Build::official("v1"), Kind::Manual)
        .unwrap()
        .unwrap();
    fs::write(&drive.slot, b"current").unwrap();
    let title = store.title();
    let slot = drive.slot.clone();
    let failure = during(
        move |step, path| {
            if step == Step::Renamed && path == title {
                fs::rename(path, path.with_file_name("displaced"))?;
                fs::create_dir_all(slot.parent().unwrap())?;
                fs::write(&slot, b"different")?;
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        },
        || store.restore(&chosen),
    );
    assert!(matches!(failure, Err(Error::Recovery)));
    drop(store);
    for _ in 0..2 {
        let reopened = drive.store();
        assert!(matches!(reopened.check(), Err(Error::Recovery)));
        assert_eq!(fs::read(&drive.slot).unwrap(), b"different");
        assert_eq!(
            fs::read(reopened.root().join("displaced/saves/slot")).unwrap(),
            b"wanted"
        );
    }
}

#[test]
fn a_file_changed_during_the_copy_before_a_start_is_changed_and_the_next_press_starts() {
    use std::cell::Cell;
    use std::rc::Rc;

    const OTHER: &[u8] = b"another program's";
    let write: fn(&Path) -> io::Result<()> = |live| fs::write(live, OTHER);
    let replace: fn(&Path) -> io::Result<()> = |live| {
        let aside = live.with_extension("aside");
        fs::write(&aside, OTHER)?;
        fs::rename(&aside, live)
    };
    let delete: fn(&Path) -> io::Result<()> = |live| fs::remove_file(live);
    let copy = "save-store/00000000/writing/files/saves/slot";
    let live = "game/data/00000000/saves/slot";
    let other = Some(OTHER);
    for (name, private, during_step, at, change, left) in [
        ("written, open", false, Step::Create, copy, write, other),
        ("replaced, open", false, Step::Create, copy, replace, other),
        ("written, copied", false, Step::Read, copy, write, other),
        ("replaced, copied", false, Step::Read, copy, replace, other),
        ("deleted, uncopied", false, Step::Read, live, delete, None),
        ("a build's own", true, Step::Read, copy, write, other),
    ] {
        // Windows lets nobody write the file or take its place while the copy has it open.
        if cfg!(windows) && during_step == Step::Create {
            continue;
        }
        let drive = Drive::new();
        let mut store = drive.store();
        store.set.private = private;
        let build = Build::official("v1");
        let at = store.data.path().join(at);
        let slot = store.title().join("saves/slot");
        fs::create_dir_all(slot.parent().unwrap()).unwrap();
        fs::write(&slot, b"wanted").unwrap();
        let theirs = slot.clone();
        let fired = Rc::new(Cell::new(false));
        let seen = Rc::clone(&fired);
        let result = during(
            move |step, path| {
                if step == during_step && path == at && !seen.replace(true) {
                    change(&theirs).unwrap();
                }
                Ok(())
            },
            || store.before(&build, false),
        );
        assert!(fired.get(), "{name}: the start never came there");
        assert!(matches!(result, Err(Error::Changed)), "{name}: {result:?}");
        assert_eq!(fs::read(&slot).ok().as_deref(), left, "{name}");
        store.before(&build, false).unwrap();
    }
}

#[test]
fn a_backup_changed_on_disk_is_still_integrity() {
    let drive = Drive::new();
    let store = drive.store();
    let chosen = store
        .backup(&Build::official("v1"), Kind::Manual)
        .unwrap()
        .unwrap();
    fs::write(chosen.contents().join("saves/slot"), b"damaged").unwrap();
    assert!(matches!(chosen.verify(&store.disk), Err(Error::Integrity)));
}
