//! A second start: it asks the window that holds the claim on the settings folder to come to the
//! front, or goes on as a window of its own.

#![cfg(any(target_os = "linux", windows))]

#[path = "common/mod.rs"]
mod common;
#[path = "launcher/harness.rs"]
mod harness;
#[path = "main_screen/opened.rs"]
#[expect(
    dead_code,
    reason = "the window test uses its own share of the helpers"
)]
mod opened;

use std::fs;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::HeadlessWindow;
use harness::{FakeCheck, Home, Run, Setup};
use sixstar::engine::state::{Answering, Folders, StartError, State, ask};
use sixstar::ui::{AppWindow, Event, Phase, Running, Screen, Stage};
use slint::ComponentHandle;

/// A window whose `front` records each token and answers `yes`.
fn answering() -> (Answering, Arc<Mutex<Vec<Option<String>>>>) {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::clone(&heard);
    let answering = Answering {
        closing: Arc::default(),
        front: Arc::new(move |token| {
            calls
                .lock()
                .expect("the calls")
                .push(token.map(str::to_owned));
            Some(true)
        }),
    };
    (answering, heard)
}

/// Opens the folders as a window does.
fn open_answering(folders: Folders, window: &Answering) -> Result<State, StartError> {
    State::open_holding(folders, None, Some(window))
}

/// Runs the program with the folders under `root` and `token` in the environment, and returns its
/// exit code and what it wrote to the terminal. One that opens a window is stopped.
fn run_program(root: &Path, token: Option<&str>) -> (Option<i32>, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sixstar"));
    #[cfg(target_os = "linux")]
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", root.join("config-home"))
        .env("XDG_DATA_HOME", root.join("data-home"))
        .env("XDG_CACHE_HOME", root.join("cache-home"));
    #[cfg(windows)]
    command
        .env("APPDATA", root.join("config-home"))
        .env("LOCALAPPDATA", root.join("data-home"))
        .env("USERPROFILE", root.join("home"));
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    let mut program = command
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the program");
    let end = Instant::now() + Duration::from_secs(20);
    while program.try_wait().expect("ask for its end").is_none() && Instant::now() < end {
        thread::sleep(Duration::from_millis(5));
    }
    drop(program.kill());
    let output = program.wait_with_output().expect("wait for its end");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// A second start ends with 0 before making a window, carrying a valid
/// `XDG_ACTIVATION_TOKEN` along; a token with a space or over 400 bytes goes without one.
#[test]
fn a_second_start_ends_with_zero_and_carries_its_token() {
    let root = tempfile::tempdir().expect("a test folder");
    let folders = Folders {
        config: root.path().join("config-home/sixstar"),
        data: root.path().join("data-home/sixstar"),
    };
    let (window, heard) = answering();
    let _holder = open_answering(folders, &window).expect("the holder's claim");

    let (code, stderr) = run_program(root.path(), None);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(*heard.lock().expect("the calls"), [None]);

    let (code, stderr) = run_program(root.path(), Some("activation-token"));
    assert_eq!(code, Some(0), "{stderr}");
    let too_long = "t".repeat(401);
    let (code, stderr) = run_program(root.path(), Some("a token with spaces"));
    assert_eq!(code, Some(0), "{stderr}");
    let (code, stderr) = run_program(root.path(), Some(&too_long));
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(
        *heard.lock().expect("the calls"),
        [None, Some("activation-token".to_owned()), None, None]
    );
    assert!(
        !folders_have_settings(root.path()),
        "the second start touched the settings"
    );
}

fn folders_have_settings(root: &Path) -> bool {
    root.join("config-home/sixstar/settings.json").exists()
}

/// A second start on another display is not answered by the window on the first: it gets today's
/// refused window instead of a silent end. Each side runs in its own child, where its `DISPLAY`
/// is its own. It takes its second because a holder on another display gives no answer.
#[cfg(target_os = "linux")]
#[test]
fn a_second_start_on_another_display_is_not_answered() {
    let root = tempfile::tempdir().expect("a test folder");
    let folders = Folders {
        config: root.path().join("config-home/sixstar"),
        data: root.path().join("data-home/sixstar"),
    };
    let exe = std::env::current_exe().expect("this test program");
    let ready = root.path().join("ready");
    let mut holder = Command::new(&exe)
        .args([
            "--exact",
            "--ignored",
            "child_holds_the_claim_for_a_display",
        ])
        .env_clear()
        .env("DISPLAY", ":0")
        .env("SIXSTAR_CONFIG", &folders.config)
        .env("SIXSTAR_DATA", &folders.data)
        .env("SIXSTAR_READY", &ready)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .expect("start the holder");
    let end = Instant::now() + Duration::from_secs(10);
    while !ready.exists() {
        assert!(Instant::now() < end, "the holder did not hold the claim");
        assert!(
            holder.try_wait().expect("ask the holder").is_none(),
            "the holder ended"
        );
        thread::sleep(Duration::from_millis(5));
    }
    let run_asker = |display: &str, wayland: Option<&str>, answer: &str| {
        let mut command = Command::new(&exe);
        command
            .args(["--exact", "--ignored", "child_asks_the_claim"])
            .env_clear()
            .env("DISPLAY", display)
            .env("SIXSTAR_CONFIG", &folders.config)
            .env("SIXSTAR_ANSWER", answer);
        if let Some(wayland) = wayland {
            command.env("WAYLAND_DISPLAY", wayland);
        }
        let out = command.output().expect("start the asker");
        assert!(
            out.status.success(),
            "{display} {wayland:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_asker(":1", None, "no");
    run_asker(":0", None, "yes");
    run_asker(":0", Some("wayland-9"), "yes");
    drop(holder.kill());
    drop(holder.wait());
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started by another test with its own environment"]
fn child_holds_the_claim_for_a_display() {
    let folders = Folders {
        config: PathBuf::from(std::env::var_os("SIXSTAR_CONFIG").expect("the test set the config")),
        data: PathBuf::from(std::env::var_os("SIXSTAR_DATA").expect("the test set the data")),
    };
    let (window, _) = answering();
    let _holder = open_answering(folders, &window).expect("the holder's claim");
    let ready = PathBuf::from(std::env::var_os("SIXSTAR_READY").expect("the test set the ready"));
    fs::write(ready, b"").expect("the ready mark");
    let mut line = String::new();
    drop(std::io::stdin().read_line(&mut line));
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started by another test with its own environment"]
fn child_asks_the_claim() {
    let config =
        PathBuf::from(std::env::var_os("SIXSTAR_CONFIG").expect("the test set the config"));
    let wanted = std::env::var("SIXSTAR_ANSWER").expect("the test set the answer") == "yes";
    assert_eq!(ask(&config), wanted, "the second start's answer");
}

/// A window refused the claim asks the holder: at a `yes` it closes itself as a second start.
#[test]
fn a_window_refused_the_claim_asks_the_holder_and_closes_itself() {
    let home = Home::new("refused-asks");
    let (holder, heard) = answering();
    let _state = open_answering(home.folders(), &holder).expect("the holder's claim");
    let (refusing, _) = answering();
    let mut run = Run::start_with_answering(
        &home,
        &FakeCheck::default(),
        Setup::default(),
        Some(refusing),
    );
    let closed = run.until("the refused window closes itself", |screen| screen.close);
    assert!(closed.close);
    assert_eq!(heard.lock().expect("the calls").len(), 1);
    let log = run.log.lock().expect("the log").clone();
    assert!(
        log.iter().any(|line| line == sixstar::ui::ALREADY_OPEN),
        "{log:?}"
    );
    drop(run);
}

/// A window whose settings folder could not be opened holds no claim and answers nobody.
#[test]
fn a_window_without_the_claim_answers_nobody() {
    let home = Home::new("no-config");
    let folders = home.folders();
    fs::create_dir_all(folders.config.parent().expect("a parent")).expect("the parent folder");
    fs::write(&folders.config, b"not a folder").expect("write a file where the folder goes");
    let (window, _) = answering();
    let error = open_answering(folders.clone(), &window).expect_err("no config folder");
    assert!(
        matches!(error, StartError::ConfigFolder { .. }),
        "{error:?}"
    );
    let started = Instant::now();
    assert!(!ask(&folders.config));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "the second start waited though nobody listens: {:?}",
        started.elapsed()
    );
}

/// A window whose data folder was refused after opening still holds the claim and answers.
#[test]
fn a_window_refused_its_data_folder_still_answers() {
    let home = Home::new("judged-data");
    let folders = home.folders();
    let (window, heard) = answering();
    let mut state = open_answering(folders.clone(), &window).expect("open");
    let game = folders.data.parent().expect("a parent").to_owned();
    state.settings_mut().game_folder = Some(game);
    state.settings_mut().game_exe = Some(home.root.join("game.exe"));
    assert!(state.judge().is_err(), "the data folder was judged usable");
    assert!(ask(&folders.config));
    assert_eq!(heard.lock().expect("the calls").len(), 1);
    drop(state);
    assert!(!ask(&folders.config));
}

/// A claim held by a start without a window (`--play`) answers nobody: the second start opens the
/// refused window as today. On Linux the claim is what it asks, so it waits out its second first.
#[test]
fn a_holder_without_a_window_answers_nobody() {
    let home = Home::new("play-holder");
    let folders = home.folders();
    let _holder = State::open(folders.clone()).expect("the claim of a start without a window");
    let started = Instant::now();
    assert!(!ask(&folders.config));
    let waited = started.elapsed() >= Duration::from_millis(900);
    assert_eq!(waited, cfg!(target_os = "linux"), "{:?}", started.elapsed());
    let (window, _) = answering();
    let mut run =
        Run::start_with_answering(&home, &FakeCheck::default(), Setup::default(), Some(window));
    let refused = run.until("the refused window", |screen| {
        screen.check_answered && screen.stage != Stage::Checking
    });
    assert_eq!(
        refused.stage,
        Stage::Blocked("Another SixStar window is already open.".to_owned())
    );
}

/// One settings folder spelled two ways, and one that does not exist yet under a linked folder,
/// share one claim; two different settings folders have two.
#[test]
fn one_settings_folder_has_one_claim_and_two_folders_two() {
    let root = tempfile::tempdir().expect("a test folder");
    let real = root.path().join("real");
    fs::create_dir_all(&real).expect("the real folder");
    let link = root.path().join("link");
    #[cfg(target_os = "linux")]
    std::os::unix::fs::symlink(&real, &link).expect("the link");
    #[cfg(windows)]
    junction::create(&real, &link).expect("the link");
    let (first, heard) = answering();
    let folders = Folders {
        config: link.join("missing/sixstar"),
        data: root.path().join("data-a"),
    };
    let _state = open_answering(folders.clone(), &first).expect("the claim");
    fs::create_dir_all(&folders.config).expect("make the settings folder");
    let spelled = Folders {
        config: real.join("missing/sixstar"),
        data: root.path().join("data-a"),
    };
    assert!(ask(&spelled.config), "the other spelling missed the claim");
    assert_eq!(heard.lock().expect("the calls").len(), 1);
    let other = Folders {
        config: root.path().join("other/sixstar"),
        data: root.path().join("data-b"),
    };
    let (second, other_heard) = answering();
    let _other = open_answering(other.clone(), &second).expect("the other claim");
    assert!(ask(&other.config));
    assert_eq!(other_heard.lock().expect("the calls").len(), 1);
    assert_eq!(heard.lock().expect("the calls").len(), 1);
}

/// After a `no`, the second start asks again until its second is over and is answered by the new
/// version once it holds the claim; fifty tries with the moment the second start runs varied.
#[test]
fn a_second_start_after_a_no_is_answered_by_the_new_version() {
    for attempt in 0..50_u64 {
        let root = tempfile::tempdir().expect("a test folder");
        let folders = Folders {
            config: root.path().join("config-home/sixstar"),
            data: root.path().join("data-home/sixstar"),
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let old = Answering {
            closing: Arc::default(),
            front: Arc::new(move |_| {
                seen.fetch_add(1, Ordering::SeqCst);
                Some(false)
            }),
        };
        let first = open_answering(folders.clone(), &old).expect("the old window");
        let folder = folders.config.clone();
        let asking = thread::spawn(move || ask(&folder));
        let end = Instant::now() + Duration::from_secs(5);
        while calls.load(Ordering::SeqCst) == 0 {
            assert!(
                Instant::now() < end,
                "attempt {attempt}: the old window was never asked"
            );
            thread::sleep(Duration::from_millis(1));
        }
        thread::sleep(Duration::from_millis((attempt * 7) % 20));
        drop(first);
        thread::sleep(Duration::from_millis((attempt * 3) % 10));
        let (newer, _) = answering();
        let second = open_answering(folders, &newer).expect("the new window");
        assert!(
            asking.join().expect("the ask"),
            "attempt {attempt}: the new version did not answer within the second"
        );
        drop(second);
    }
}

/// A second start while the window closes, at varied moments, leaves one window in the end.
#[test]
fn a_second_start_while_the_window_closes_leaves_one_window() {
    let threads: Vec<_> = (0..10_u64)
        .map(|worker| {
            thread::spawn(move || {
                for round in 0..5_u64 {
                    let attempt = worker * 5 + round;
                    let root = tempfile::tempdir().expect("a test folder");
                    let folders = Folders {
                        config: root.path().join("config-home/sixstar"),
                        data: root.path().join("data-home/sixstar"),
                    };
                    let (window, _) = answering();
                    let state = open_answering(folders.clone(), &window).expect("window");
                    // The close has begun: from here on the window answers `no`.
                    window.closing.store(true, Ordering::SeqCst);
                    let folder = folders.config.clone();
                    let asking = thread::spawn(move || ask(&folder));
                    thread::sleep(Duration::from_millis(attempt % 12));
                    drop(state);
                    assert!(!asking.join().expect("the ask"), "attempt {attempt}");
                    let (next, _) = answering();
                    let second = open_answering(folders.clone(), &next).expect("window");
                    assert!(ask(&folders.config), "attempt {attempt}");
                    drop(second);
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("the worker");
    }
}

/// Two second starts at the same moment both end with 0.
#[test]
fn two_second_starts_at_the_same_moment_both_end() {
    let root = tempfile::tempdir().expect("a test folder");
    let folders = Folders {
        config: root.path().join("config-home/sixstar"),
        data: root.path().join("data-home/sixstar"),
    };
    let (window, heard) = answering();
    let _state = open_answering(folders.clone(), &window).expect("the claim");
    let barrier = Arc::new(Barrier::new(2));
    let folder = folders.config;
    let ask_together = |barrier: Arc<Barrier>, folder: std::path::PathBuf| {
        thread::spawn(move || {
            barrier.wait();
            ask(&folder)
        })
    };
    let one = ask_together(Arc::clone(&barrier), folder.clone());
    let two = ask_together(barrier, folder);
    assert!(one.join().expect("one"));
    assert!(two.join().expect("two"));
    assert_eq!(heard.lock().expect("the calls").len(), 2);
}

/// Two first starts at the same moment leave one window in the end, fifty tries: the refused one
/// asks the holder, gets `yes` and closes itself. Each refused start waits out the claim's
/// two-second closing wait, so the tries run ten at a time.
#[test]
fn two_first_starts_at_the_same_moment_leave_one_window() {
    let workers: Vec<_> = (0..10_u64)
        .map(|worker| {
            thread::spawn(move || {
                for round in 0..5_u64 {
                    let attempt = worker * 5 + round;
                    let home = Home::new(&format!("two-firsts-{attempt}"));
                    let (one, one_seen) = answering();
                    let (two, two_seen) = answering();
                    let barrier = Arc::new(Barrier::new(2));
                    let (mut a, mut b) = thread::scope(|scope| {
                        let (home, barrier) = (&home, &barrier);
                        let one = scope.spawn(move || {
                            barrier.wait();
                            Run::start_with_answering(
                                home,
                                &FakeCheck::default(),
                                Setup::default(),
                                Some(one),
                            )
                        });
                        let two = scope.spawn(move || {
                            barrier.wait();
                            Run::start_with_answering(
                                home,
                                &FakeCheck::default(),
                                Setup::default(),
                                Some(two),
                            )
                        });
                        (
                            one.join().expect("the first start"),
                            two.join().expect("the second start"),
                        )
                    });
                    let first = a.until("the first start settles", |screen| {
                        screen.check_answered || screen.close
                    });
                    let second = b.until("the second start settles", |screen| {
                        screen.check_answered || screen.close
                    });
                    let (closed_seen, open_seen) = if first.close {
                        assert!(!second.close, "attempt {attempt}: both windows closed");
                        (&one_seen, &two_seen)
                    } else {
                        assert!(second.close, "attempt {attempt}: neither window closed");
                        (&two_seen, &one_seen)
                    };
                    assert_eq!(closed_seen.lock().expect("the calls").len(), 0);
                    assert_eq!(open_seen.lock().expect("the calls").len(), 1);
                    assert!(ask(&home.folders().config));
                    assert_eq!(open_seen.lock().expect("the calls").len(), 2);
                    drop(a);
                    drop(b);
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().expect("the worker");
    }
}

/// A stuck window answers nothing for its second, and a later start is answered once it runs
/// again.
#[test]
fn a_stuck_window_says_nothing_and_a_later_start_is_answered() {
    let root = tempfile::tempdir().expect("a test folder");
    let folders = Folders {
        config: root.path().join("config-home/sixstar"),
        data: root.path().join("data-home/sixstar"),
    };
    let stuck = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&stuck);
    let window = Answering {
        closing: Arc::default(),
        front: Arc::new(move |_| {
            let end = Instant::now() + Duration::from_secs(1);
            while flag.load(Ordering::SeqCst) {
                if Instant::now() >= end {
                    return None;
                }
                thread::sleep(Duration::from_millis(1));
            }
            Some(true)
        }),
    };
    let state = open_answering(folders.clone(), &window).expect("the claim");
    let started = Instant::now();
    assert!(!ask(&folders.config), "a stuck window answered");
    assert!(
        started.elapsed() >= Duration::from_millis(900),
        "the second start did not wait out its second: {:?}",
        started.elapsed()
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the second start waited past its second: {:?}",
        started.elapsed()
    );
    stuck.store(false, Ordering::SeqCst);
    assert!(ask(&folders.config), "the window came back unanswered");
    drop(state);
}

/// The close button sets the flag when no game runs.
#[test]
fn the_close_button_sets_the_closing_flag() {
    let headless = HeadlessWindow::install();
    let window = AppWindow::new().expect("create the window");
    window.on_event(drop);
    let closing = sixstar::ui::answering(&window).closing;
    window.display(&Screen::default());
    window.show().expect("show the window");
    headless.close();
    assert!(
        closing.load(Ordering::SeqCst),
        "closing by its button left the flag clear"
    );
}

/// A screen with `close` sets the flag when it arrives.
#[test]
fn a_closing_screen_sets_the_closing_flag() {
    let _headless = HeadlessWindow::install();
    let window = AppWindow::new().expect("create the window");
    let closing = sixstar::ui::answering(&window).closing;
    window.display(&Screen {
        close: true,
        ..Screen::default()
    });
    assert!(
        closing.load(Ordering::SeqCst),
        "a closing screen left the flag clear"
    );
}

/// The question "Stop the game and close?" is not closing and sets the flag only at its click.
#[test]
fn the_close_question_is_not_closing_until_stop_and_close_is_clicked() {
    let running = Screen {
        stage: Stage::Running(Running {
            phase: Phase::Playing,
            since: None,
            lines: Vec::new(),
        }),
        ..Screen::default()
    };
    let opened = opened::Opened::new(&running, (1000, 680));
    let closing = sixstar::ui::answering(&opened.window).closing;
    opened.headless.close();
    opened.settle();
    assert!(
        !closing.load(Ordering::SeqCst),
        "the question counted as closing"
    );
    opened.invoke("Stop and close");
    opened.settle();
    assert!(
        closing.load(Ordering::SeqCst),
        "Stop and close left the flag clear"
    );
    assert_eq!(opened.events(), [Event::StopAndClose]);
}
