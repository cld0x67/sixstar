use std::fs;
use std::os::unix::fs::symlink;

use sixstar::engine::sandbox::{Error, check_extra};

use super::{Fixture, extra, fixture, lines, probe, questions};

#[test]
fn private_run_masks_shared_progress_and_rejects_extra_routes_to_the_store() {
    let fixture = Fixture::new();
    fixture.open_session();
    let data = fixture.path("home/.local/share/launcher");
    let store = data.join("save-store");
    let active = store.join("0000A1B2/sets/larp");
    let shared = fixture.game().join("data");
    fs::remove_file(&shared).unwrap();
    let other = store.join("0000A1B2/sets/build-61");
    let backup = store.join("0000A1B2/backups");
    let work = store.join("0000A1B2/staging");
    for place in [&shared, &active, &other, &backup, &work] {
        fs::create_dir_all(place).unwrap();
        fs::write(place.join("progress"), b"bytes").unwrap();
    }
    let alias = fixture.path("disk/alias");
    symlink(&backup, &alias).unwrap();
    let (own, common, hidden, copies, stage) = (
        active.display(),
        shared.display(),
        other.display(),
        backup.display(),
        work.display(),
    );
    let mut sandbox = fixture.sandbox(&questions(&format!(
        "read {own}/progress\nwrite {own}\nread {common}/progress\nwrite {common}\nread {hidden}/progress\nread {copies}/progress\nread {stage}/progress"
    )));
    sandbox.saves.private = Some(active.clone());
    assert_eq!(
        probe::answers(&fixture::text(fixture.run(&sandbox))),
        lines(&format!(
            "read {own}/progress = bytes\nwrite {own} = ok\nread {common}/progress = No such file or directory\nwrite {common} = Read-only file system\nread {hidden}/progress = No such file or directory\nread {copies}/progress = No such file or directory\nread {stage}/progress = No such file or directory"
        ))
    );
    assert_eq!(fs::read(active.join("written")).unwrap(), b"");
    assert!(!shared.join("written").try_exists().unwrap());
    assert_eq!(fs::read(shared.join("progress")).unwrap(), b"bytes");
    let inside = active.join("0000A1B2/saves");
    fs::create_dir_all(&inside).unwrap();
    fs::write(inside.join("slot"), b"private").unwrap();
    let mut control = fixture.sandbox(&questions(&format!("read {own}/0000A1B2/saves/slot")));
    control.saves.private = Some(active.clone());
    control.extra = vec![extra(fixture.path("disk/mods"), false)];
    assert!(matches!(check_extra(&control).as_slice(), [Ok(())]));
    assert_eq!(
        probe::answers(&fixture::text(fixture.run(&control))),
        format!("read {own}/0000A1B2/saves/slot = private")
    );
    for path in [
        &data,
        &store,
        &backup,
        &work,
        &alias,
        &active,
        &inside,
        &other,
        &backup.join("progress"),
    ] {
        for writable in [false, true] {
            sandbox.extra = vec![extra(path.to_owned(), writable)];
            assert!(matches!(
                &check_extra(&sandbox)[..],
                [Err(Error::Protected { .. })]
            ));
            assert!(matches!(
                fixture.start(&sandbox),
                Err(Error::Protected { .. })
            ));
        }
    }
    let previous = fixture.path("disk/previous");
    sandbox.saves.other_data_folders = vec![previous.clone()];
    for path in [previous.join("game/data"), previous.join("save-store")] {
        fs::create_dir_all(&path).unwrap();
        sandbox.extra = vec![extra(path, false)];
        assert!(matches!(
            &check_extra(&sandbox)[..],
            [Err(Error::Protected { .. })]
        ));
        assert!(matches!(
            fixture.start(&sandbox),
            Err(Error::Protected { .. })
        ));
    }
    assert_eq!(fs::read(shared.join("progress")).unwrap(), b"bytes");
}
