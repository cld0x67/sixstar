//! A stand-in Steam process on the real process list, the press asked while it runs, and the
//! answer when Steam's running state cannot be read.

use std::cell::Cell;
use std::fs;
use std::io;
use std::process::{Child, Command};
use std::thread;
use std::time::Duration;

#[cfg(target_os = "linux")]
use std::os::unix::fs::symlink;

use sixstar::engine::steam::{self, Failure, Outcome};

use crate::fixture::{Home, native, real_entry, shortcuts, tree, wait_for, write};

const READY: &str = "SIXSTAR_STEAM_STAND_IN_READY";

struct StandIn {
    child: Child,
    _folder: tempfile::TempDir,
}

impl Drop for StandIn {
    fn drop(&mut self) {
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

#[cfg(target_os = "linux")]
fn stand_in(name: &str) -> StandIn {
    let folder = tempfile::tempdir().expect("a stand-in folder");
    let link = folder.path().join(name);
    symlink(std::env::current_exe().expect("the test binary"), &link).expect("stand-in name");
    let child = Command::new(&link)
        .args(["running::holds_until_killed", "--exact", "--ignored"])
        .spawn()
        .expect("start the stand-in");
    let comm = format!("/proc/{}/comm", child.id());
    let expected = format!("{name}\n");
    assert!(
        wait_for(Duration::from_secs(5), || {
            fs::read_to_string(&comm).is_ok_and(|text| text == expected)
        }),
        "the stand-in is named {name}"
    );
    StandIn {
        child,
        _folder: folder,
    }
}

#[cfg(windows)]
fn stand_in(name: &str) -> StandIn {
    let folder = tempfile::tempdir().expect("a stand-in folder");
    let program = folder.path().join(name);
    fs::copy(std::env::current_exe().expect("the test binary"), &program).expect("stand-in copy");
    let ready = folder.path().join("ready");
    let child = Command::new(&program)
        .args(["running::holds_until_killed", "--exact", "--ignored"])
        .env(READY, &ready)
        .spawn()
        .expect("start the stand-in");
    assert!(
        wait_for(Duration::from_secs(10), || ready.exists()),
        "the stand-in runs"
    );
    StandIn {
        child,
        _folder: folder,
    }
}

#[test]
#[ignore = "the stand-in process named steam"]
fn holds_until_killed() {
    if let Some(path) = std::env::var_os(READY) {
        fs::write(path, b"ready").expect("ready marker");
    }
    thread::sleep(Duration::from_secs(30));
}

#[test]
fn a_running_steam_process_is_seen_and_stops_a_press_until_it_ends() {
    let home = Home::new();
    let root = home.native_root();
    home.user_config(&root, "12345");
    let places = home.places();
    // The stand-ins share the real process table, so they run one after another in this one test.
    #[cfg(target_os = "linux")]
    let near = stand_in("steamwebhelper");
    #[cfg(windows)]
    let near = stand_in("steamwebhelper.exe");
    assert!(!steam::running().expect("Steam's running state"));
    drop(near);

    #[cfg(target_os = "linux")]
    let stand_in = stand_in("steam");
    #[cfg(windows)]
    let stand_in = stand_in("Steam.EXE");
    let before = tree(&home.base);
    assert!(steam::running().expect("Steam's running state"));

    let refused = steam::add(&[native(&root)], &places, steam::running);

    assert_eq!(refused.users.len(), 1);
    assert_eq!(
        refused.users[0].outcome,
        Outcome::Failed(Failure::SteamRunning)
    );
    assert_eq!(tree(&home.base), before);
    drop(stand_in);
    assert!(!steam::running().expect("Steam's running state"));

    let added = steam::add(&[native(&root)], &places, steam::running);

    assert_eq!(added.users.len(), 1);
    assert_eq!(added.users[0].outcome, Outcome::Added);
    assert!(home.shortcuts_path(&root, "12345").exists());
}

#[test]
fn when_steam_running_cannot_be_told_nothing_is_written_and_it_is_not_named_running() {
    let home = Home::new();
    let root = home.native_root();
    let config = home.user_config(&root, "100");
    home.user_config(&root, "200");
    let existing = shortcuts(&[real_entry("0", "Other", "/games/other.exe", "")]);
    write(&config.join("shortcuts.vdf"), &existing);
    let places = home.places();
    let before = tree(&home.base);

    let unknown = || {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "no process list",
        ))
    };
    let report = steam::add(&[native(&root)], &places, unknown);

    assert_eq!(report.users.len(), 2);
    assert_ne!(
        report.users[0].outcome,
        Outcome::Failed(Failure::SteamRunning)
    );
    for user in &report.users {
        assert!(
            matches!(&user.outcome, Outcome::Failed(Failure::SteamUnknown { .. })),
            "{:?}",
            user.outcome
        );
    }
    assert_eq!(tree(&home.base), before);

    // Mid-press, right before the second user's file: that user is refused too.
    let home = Home::new();
    let root = home.native_root();
    home.user_config(&root, "100");
    home.user_config(&root, "200");
    let places = home.places();
    let calls = Cell::new(0_u32);
    let unknown = || {
        calls.set(calls.get() + 1);
        if calls.get() == 4 {
            Err(io::Error::other("no process list"))
        } else {
            Ok(false)
        }
    };
    let report = steam::add(&[native(&root)], &places, unknown);
    assert_eq!(report.users[0].outcome, Outcome::Added);
    assert!(matches!(
        &report.users[1].outcome,
        Outcome::Failed(Failure::SteamUnknown { .. })
    ));
    assert!(home.shortcuts_path(&root, "100").exists());
    assert!(!home.shortcuts_path(&root, "200").exists());
}
