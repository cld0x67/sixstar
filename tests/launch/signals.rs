//! SIGTERM, SIGINT and SIGHUP to a launcher that plays without a window stop the game, as Lutris,
//! Steam and Ctrl+C send them.

use std::env;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use sixstar::engine::launch;
use sixstar::engine::watch::Verdict;

use crate::fixture::{Fixture, wait_until};
use crate::start::{in_namespace, sandbox_of};

const ROOT: &str = "SIXSTAR_TEST_SIGNALLED_ROOT";
const EXPECTED: &str = "SIXSTAR_TEST_SIGNAL";

#[test]
#[ignore = "the launcher that the next test starts and signals"]
fn signalled_launcher() {
    let root = PathBuf::from(env::var_os(ROOT).expect("only a test starts this"));
    let expected: i32 = env::var(EXPECTED)
        .expect("the signal")
        .parse()
        .expect("a number");
    let fixture = Fixture::at(root);
    fixture.umu("sleep 1000");
    let mut game = launch::start(&fixture.silent(), &fixture.desktop(), |_| {}).expect("the start");
    let signals = launch::stop_on_signals(game.stopper()).expect("catch the signals");
    std::fs::write(fixture.path("run/catching"), "").expect("say so");
    while !game.has_ended() {
        game.status();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(game.wait().ending.verdict, Verdict::Stopped);
    assert_eq!(signals.received(), Some(expected));
}

#[test]
fn each_signal_of_a_caller_stops_the_game_within_5_s() {
    for signal in [Signal::TERM, Signal::INT, Signal::HUP] {
        let fixture = Fixture::new();
        let mut launcher = Command::new(env::current_exe().expect("the test knows its own file"))
            .args(["--exact", "signals::signalled_launcher", "--ignored"])
            .env(ROOT, &fixture.root)
            .env(EXPECTED, signal.as_raw().to_string())
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .spawn()
            .expect("start the launcher");
        let namespace = sandbox_of(&fixture);
        wait_until("the launcher catches signals", || {
            fixture.path("run/catching").exists()
        });
        let pid = Pid::from_raw(i32::try_from(launcher.id()).expect("a number")).expect("not 0");
        let sent = Instant::now();
        kill_process(pid, signal).expect("signal the launcher");
        wait_until("the game ends", || in_namespace(&namespace).is_empty());
        assert!(
            sent.elapsed() < Duration::from_secs(5),
            "{signal:?}: {:?}",
            sent.elapsed()
        );
        let status = launcher.wait().expect("the launcher ends");
        assert!(status.success(), "{signal:?}: {status}");
    }
}
