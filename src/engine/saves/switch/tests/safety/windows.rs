use std::cell::Cell;
use std::fs;
use std::rc::Rc;

use super::{Build, Drive, Kind, Step, during};
use crate::engine::launch;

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

#[test]
fn a_windows_writer_and_a_save_walk_cannot_share_an_ancestor() {
    use std::os::windows::fs::OpenOptionsExt;

    let drive = Drive::new();
    let store = drive.store();
    let build = Build::official("v1");
    let ancestor = store.root();
    let open_writer = |path: &std::path::Path| {
        fs::OpenOptions::new()
            .write(true)
            .custom_flags(0x0200_0000 | 0x0020_0000)
            .open(path)
    };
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
