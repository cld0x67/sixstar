//! A window whose settings file can be neither read nor moved aside while it starts: it says so,
//! leaves the file as it is and opens by itself once the file is free. Another program holds the
//! file so on Windows; no program can on Linux, where a fault point refuses the move aside.
//!
//! The windows here run on their real clock, on which they ask for the file once a second.

#![expect(
    clippy::unwrap_used,
    reason = "a helper that cannot do its part fails its test"
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;

#[cfg(windows)]
use super::mod_windows_tests::parts_with_a_game;
#[cfg(target_os = "linux")]
use super::open_updates;
#[cfg(target_os = "linux")]
use super::tests::{home_folders, parts_on};
use super::{Access, Event, Message, Parts, Screen, Stage, Worker, deliver, test_day};
#[cfg(target_os = "linux")]
use crate::engine::state::settings_fault;
use crate::engine::state::{ExtraFolder, OwnPreset, Profile, Settings, StartError, State};
use crate::ui::words;

/// Lets go of the settings file, which holds the person's settings whole by then.
type Release = Box<dyn FnOnce() + Send>;

/// The day of the built-in list, on which the time goes on.
fn clock() -> SystemTime {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    test_day() + START.elapsed()
}

/// What a window needs, and the settings file as an earlier window left it: no key the window
/// reads has its default there but `sound`, which is on.
fn window_with_settings(root: &Path) -> Parts {
    #[cfg(target_os = "linux")]
    let parts = {
        let (folders, settings) = home_folders(root);
        let updates = open_updates(&folders, &settings, |_| {}).unwrap();
        parts_on(root, folders, updates)
    };
    #[cfg(windows)]
    let parts = parts_with_a_game(root);
    let folders = parts.folders.as_ref().unwrap().clone();
    let one = |name: &str| BTreeMap::from([(name.to_owned(), "1".to_owned())]);
    let mut settings = Settings::load(&folders.config).settings;
    for name in ["chosen", "films"] {
        fs::create_dir_all(root.join(name)).unwrap();
    }
    settings.data_folder = Some(root.join("chosen"));
    settings.controllers = false;
    settings.network = true;
    settings.microphone = true;
    settings.extra_folders = vec![ExtraFolder::new(root.join("films"), true)];
    settings.sandbox_off = true;
    settings.lists_off = true;
    settings.mods_agreed = true;
    settings.own_presets = vec![OwnPreset::new("Evening".to_owned(), BTreeMap::new())];
    settings.profile = Profile::own("Evening".to_owned());
    settings.decisions = BTreeMap::from([("vsync".to_owned(), 2)]);
    settings.extra_variables = one("DXVK_HDR");
    settings.hdr = true;
    settings.ntsync = false;
    settings.daily_update_check = false;
    settings.interface_size = 125;
    settings.start_maximized = true;
    settings.window_size = Some([1300, 900]);
    settings.automatic_backups = false;
    let link = "https://forge.example/maker/larp";
    settings.own_builds.add(link, true).expect("a link");
    let host = "https://host.example/list/";
    settings.sources.add_host(host).expect("a host");
    settings.save(&folders.config).unwrap();
    // Records the data folder as used, as the first window that opened on it did.
    State::open(folders).unwrap().judge().unwrap();
    parts
}

fn says_held(screen: &Screen) -> bool {
    let held = StartError::SettingsHeld {
        path: "settings.json".into(),
    };
    screen.stage == Stage::Blocked(words::start_error(&held, None))
}

/// Runs a window, which hands each screen that says its settings are held to `refused`, and gives
/// the first `wanted` one with its time; `None` when none came within ten seconds.
fn run(
    mut parts: Parts,
    refused: impl Fn(&Screen, &mpsc::Sender<Message>) + Send + 'static,
    wanted: impl Fn(&Screen) -> bool + Send + 'static,
) -> Option<(Screen, Instant)> {
    parts.clock = clock;
    let (sender, receiver) = mpsc::channel();
    let found = Arc::new(Mutex::new(None));
    let show = {
        let (found, sender) = (Arc::clone(&found), sender.clone());
        move |screen: Screen| {
            if says_held(&screen) {
                refused(&screen, &sender);
            } else if wanted(&screen) {
                let mut found = found.lock().unwrap();
                found.get_or_insert_with(|| (screen, Instant::now()));
                deliver(&sender, Message::Quit);
            }
        }
    };
    let late = sender.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(10));
        deliver(&late, Message::Quit);
    });
    Worker::new(parts, Box::new(show), sender).run(&receiver);
    found.lock().unwrap().take()
}

/// Starts a window while `hold` keeps the settings file from it, has the person turn sound off
/// meanwhile where `turns_sound_off`, and lets go. The window shows the file's settings within
/// three seconds, and nothing but that switch changed in the file.
fn waits_for(hold: impl FnOnce(&Path) -> Release, turns_sound_off: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let parts = window_with_settings(&root);
    let file = root.join("config/settings.json");
    let before = fs::read(&file).unwrap();
    let release = Mutex::new(Some(hold(&file)));
    let released = Arc::new(Mutex::new(None));
    let refused = {
        let (file, before) = (file.clone(), before.clone());
        let released = Arc::clone(&released);
        move |screen: &Screen, sender: &mpsc::Sender<Message>| {
            if turns_sound_off && screen.allowed.contains(&Access::Sound) {
                let off = Event::Allow(Access::Sound, false);
                deliver(sender, Message::Event(off));
                return;
            }
            let Some(release) = release.lock().unwrap().take() else {
                return;
            };
            let aside = file.with_file_name("settings.json.unreadable");
            assert!(!aside.exists(), "the held file was moved aside");
            release();
            assert!(fs::read(&file).unwrap() == before, "the held file changed");
            *released.lock().unwrap() = Some(Instant::now());
        }
    };
    let (screen, opened) = run(parts, refused, |_| true).expect("the settings never opened");
    let released = released.lock().unwrap().expect("no refusal was shown");
    assert!(opened - released < Duration::from_secs(3));

    assert_eq!(screen.folder.path(), Some(&*root.join("game")));
    assert_eq!(screen.exe.path(), Some(&*root.join("game/game.exe")));
    let mut allowed = vec![Access::Network, Access::Microphone];
    allowed.extend((!turns_sound_off).then_some(Access::Sound));
    assert_eq!(screen.allowed, allowed.into_iter().collect());
    assert_eq!(screen.more.window.kept_size, Some([1300, 900]));
    assert_eq!(screen.more.folders.extra.len(), 1);
    assert_eq!(screen.picture.profiles.last().unwrap(), "Evening");
    assert_eq!(screen.builds.own.len(), 1);

    let mut kept: Value = serde_json::from_slice(&before).unwrap();
    kept["sound"] = (!turns_sound_off).into();
    let after: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(after, kept);
    assert!(
        !file.with_file_name("settings.json.unreadable").exists(),
        "a good file was moved aside"
    );
}

#[cfg(windows)]
mod held {
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    const READ: u32 = 1;
    const DELETE: u32 = 4;

    /// Opens the file as another program does, sharing `shares` with everybody else.
    fn holding(shares: u32) -> impl FnOnce(&Path) -> Release {
        move |file| {
            let mut options = OpenOptions::new();
            let held = options.read(true).share_mode(shares).open(file).unwrap();
            Box::new(move || drop(held))
        }
    }

    #[test]
    fn a_file_another_program_holds_comes_back_by_itself() {
        waits_for(holding(0), false);
    }

    #[test]
    fn a_switch_moved_during_the_hold_goes_on_top_of_the_files_settings() {
        waits_for(holding(0), true);
    }

    #[test]
    fn a_file_held_from_reading_alone_is_not_moved_aside() {
        waits_for(holding(DELETE), false);
    }

    #[test]
    fn a_file_another_program_is_still_writing_comes_back_whole() {
        let writing = |file: &Path| -> Release {
            let whole = fs::read(file).unwrap();
            let mut options = OpenOptions::new();
            let options = options.write(true).truncate(true).share_mode(READ);
            let mut held = options.open(file).unwrap();
            let (first, rest) = whole.split_at(whole.len() / 2);
            held.write_all(first).unwrap();
            let rest = rest.to_vec();
            Box::new(move || held.write_all(&rest).unwrap())
        };
        waits_for(writing, false);
    }
}

#[cfg(target_os = "linux")]
mod stuck {
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Refuses every move of the settings file aside, until another fault takes its place.
    fn stay_in_place() {
        settings_fault::at("aside", || {
            stay_in_place();
            Err(ErrorKind::ResourceBusy.into())
        });
    }

    /// The part of Windows' hold Linux can play: half a file that cannot be moved aside.
    #[test]
    fn a_switch_moved_while_half_a_file_waits_goes_on_top_of_the_whole_one() {
        let half = |file: &Path| -> Release {
            let (file, whole) = (file.to_owned(), fs::read(file).unwrap());
            fs::write(&file, &whole[..whole.len() / 2]).unwrap();
            stay_in_place();
            Box::new(move || fs::write(&file, &whole).unwrap())
        };
        waits_for(half, true);
    }

    /// The three windows wait a second each.
    #[test]
    fn an_unreadable_file_that_cannot_be_moved_is_left_and_asked_for_again() {
        for (bytes, mode) in [
            ("{\"sound\": ", 0o600),
            ("{\"version\": 0}", 0o600),
            ("{\"version\": 1}", 0o000),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let parts = window_with_settings(&root);
            let file = root.join("config/settings.json");
            let aside = file.with_file_name("settings.json.unreadable");
            fs::write(&file, bytes).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            // The start alone meets it: the first time the window asks again, the move succeeds.
            settings_fault::at("aside", || Err(ErrorKind::ResourceBusy.into()));
            let refusals = Arc::new(Mutex::new(0));
            let refused = {
                let (file, aside, refusals) = (file.clone(), aside.clone(), Arc::clone(&refusals));
                move |_: &Screen, _: &mpsc::Sender<Message>| {
                    let there = fs::metadata(&file).unwrap();
                    assert_eq!(there.permissions().mode() & 0o777, mode);
                    assert_eq!(there.len(), bytes.len() as u64);
                    assert!(!aside.exists(), "{bytes}: moved aside");
                    *refusals.lock().unwrap() += 1;
                }
            };
            let says_where = |screen: &Screen| match &screen.stage {
                Stage::Advised(line) => line.contains("settings.json.unreadable"),
                _ => false,
            };
            let (screen, _) = run(parts, refused, says_where).expect("the window never opened");
            assert!(*refusals.lock().unwrap() > 0, "{bytes}: no refusal shown");
            assert_eq!(screen.folder.path(), None, "{bytes}");
            assert_eq!(fs::read_to_string(&aside).unwrap(), bytes);
            assert!(!file.exists(), "{bytes}: still in place");
        }
    }

    /// Each refusal for another window's claim waits two seconds for that window to close.
    #[test]
    fn a_refusal_that_stands_is_logged_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut parts = window_with_settings(&root);
        let folders = parts.folders.as_ref().unwrap().clone();
        let file = folders.config.join("settings.json");
        let log = Arc::new(Mutex::new(Vec::new()));
        parts.log = {
            let log = Arc::clone(&log);
            Arc::new(move |line: &str| log.lock().unwrap().push(line.to_owned()))
        };
        let (sender, _receiver) = mpsc::channel();
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        let first = State::open(folders.clone()).unwrap();
        worker.open_state();
        worker.ask_again();
        fs::write(&file, "{").unwrap();
        drop(first);
        stay_in_place();
        for _ in 0..60 {
            worker.ask_again();
        }
        assert!(worker.state.is_none());
        let path = folders.config;
        assert_eq!(
            *log.lock().unwrap(),
            [
                format!("the settings: {}", StartError::ConfigInUse { path }),
                format!("the settings: {}", StartError::SettingsHeld { path: file }),
            ]
        );
    }
}
