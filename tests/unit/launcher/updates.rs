//! Updates as the window's launcher drives them, on every system: a host of the test's own that
//! serves lists signed with the test's own key, asked through the same events the window reports.

use std::fs;
use std::path::PathBuf;
#[cfg(any(target_os = "linux", windows))]
use std::sync::Mutex;
use std::sync::{Arc, mpsc};
#[cfg(any(target_os = "linux", windows))]
use std::time::SystemTime;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Launcher, Parts, test_day, test_person};
use crate::engine::builds::{InstallError, LookupError};
use crate::engine::find;
use crate::engine::list::{CardMaker, Lists};
use crate::engine::state::{DataFolder, Folders, Settings};
use crate::engine::update::tests::{Host, Key, gone};
use crate::engine::update::{LauncherOffer, Part, Updates};
use crate::ui::Portal;
use crate::ui::screen::{Event, LauncherAction, Page, Screen, Section};

#[cfg(target_os = "linux")]
use crate::engine::hardware::Sandbox;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::hardware::{
    Card, Driver, DriverId, Kind as CardKind, Maker, Needs, Report, SystemFacts,
};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::launch;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::setup::SetupError;
#[cfg(any(target_os = "linux", windows))]
use crate::ui::screen::{Offered, Stage, StorageClear};
#[cfg(any(target_os = "linux", windows))]
use crate::ui::words;

const WAIT: Duration = Duration::from_secs(30);
const BUILT_IN: &str = include_str!("../../../src/engine/list/built-in.json");

const BAD_SIGNATURE: &str = "The update list has an invalid signature and was ignored.";
const UNREADABLE: &str = "Can't read the update list. Retrying tomorrow.";
const NO_ANSWER: &str = "No update server responded. Retrying tomorrow.";
const NEW_PRESETS: &str = "From the next start: new presets.";
const NEWER_NEEDED: &str =
    "Latest updates require a newer SixStar. Download it from the SixStar page.";
const UPDATES_DAMAGED: &str =
    "Saved updates are damaged. SixStar uses the built-in ones until you check again.";
const UNKNOWN_SETTINGS: &str = "Some new presets or fixes require a newer SixStar.";

/// A host of the list's own at which nobody answers. A list without one would send the check to
/// the program's own host.
const NOBODY: &str = "http://127.0.0.1:1/";

/// The built-in list with this serial, whose own host answers nothing.
fn list(serial: u64) -> Value {
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["serial"] = json!(serial);
    list["hosts"] = json!([NOBODY]);
    list
}

/// Another line under the first preset.
fn with_new_preset(mut list: Value) -> Value {
    list["presets"][0]["line"] = json!("Another line.");
    list
}

/// Every larp of the list at `version`, which compiles all shaders again.
fn with_larp(mut list: Value, version: &str) -> Value {
    for larp in list["larp"].as_array_mut().expect("the larps") {
        larp["version"] = json!(version);
        larp["shaders_compile_again"] = json!("full");
    }
    list
}

/// The folders of one launcher, its key, and the list it was built with.
struct Fixture {
    root: tempfile::TempDir,
    folders: Folders,
    key: Key,
    built_in: Value,
}

impl Fixture {
    /// A launcher built with `built_in`, whose person added `hosts` and picked a game.
    fn new(built_in: Value, hosts: &[String]) -> Self {
        let root = tempfile::tempdir().expect("a test folder");
        let folders = Folders {
            config: root.path().join("config"),
            data: root.path().join("data"),
        };
        let game = root.path().join("game");
        fs::create_dir_all(&game).expect("make the game folder");
        fs::write(game.join("game.exe"), b"MZ").expect("write the game's exe");
        fs::write(game.join(find::CONFIG_FILE), b"<config/>").expect("write the game's config");
        let mut settings = Settings::default();
        settings.game_folder = Some(game.clone());
        settings.game_exe = Some(game.join("game.exe"));
        for host in hosts {
            settings.sources.add_host(host).expect("a host of the test");
        }
        settings.save(&folders.config).expect("save the settings");
        Self {
            root,
            folders,
            key: Key::new(),
            built_in,
        }
    }

    fn lists(&self) -> Lists {
        Lists::open_from(
            &self.folders.config,
            &self.key.public,
            &self.built_in.to_string(),
        )
        .expect("the list the launcher is built with")
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.folders.config).settings
    }

    /// The launcher as `Parts::this_computer` connects it, over this fixture's folders and key.
    fn start(&self) -> Run {
        self.start_with(|_| {})
    }

    /// The same with `change` made to what it is connected to.
    fn start_with(&self, change: impl FnOnce(&mut Parts)) -> Run {
        let settings = self.settings();
        let hosts = settings.sources.valid_hosts().map(str::to_owned).collect();
        let (told, events) = mpsc::channel();
        let updates = Updates::start_with_hosts(
            self.lists(),
            &self.folders.config,
            None,
            settings.daily_update_check,
            hosts,
            move |event| drop(told.send(event)),
        )
        .expect("the update thread");
        let updates = Arc::new(updates);
        let mut parts = Parts {
            folders: Ok(self.folders.clone()),
            home: Some(self.root.path().to_owned()),
            portal: portal(),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            #[cfg(any(target_os = "linux", windows))]
            check: Arc::new(|_: &Needs| Report {
                cards: Vec::new(),
                card: Some(card()),
                wayland: None,
                memory: None,
                threads: Some(16),
                display: None,
                system: SystemFacts::default(),
                problems: Vec::new(),
            }),
            #[cfg(target_os = "linux")]
            trial: Arc::new(|| Sandbox::Works),
            log: Arc::new(|_: &str| {}),
            #[cfg(target_os = "linux")]
            prepare: |_, _, _, _, _| Err(SetupError::Cancelled),
            #[cfg(windows)]
            prepare: |_, _, _, _| Err(SetupError::Cancelled),
            #[cfg(target_os = "linux")]
            reset: |_, _, _, _, _| Err(SetupError::Cancelled),
            #[cfg(target_os = "linux")]
            winecfg: |_, _, _, _, _, _| Err(SetupError::Cancelled),
            #[cfg(target_os = "linux")]
            start: |_, _, _| Err(launch::StartError::AlreadyRunning),
            #[cfg(windows)]
            start: |_| Err(launch::StartError::AlreadyRunning),
            #[cfg(windows)]
            raise_shader_heap: |_, mebibytes| {
                Err(crate::engine::hardware::HeapError::Size { mebibytes })
            },
            updates: Some(Arc::clone(&updates)),
            update_events: Some(events),
            clock: test_day,
            download_folder: Some(self.root.path().join("downloads")),
            person: test_person(),
            look_up: Arc::new(|_, _| Err(LookupError::Cancelled)),
            install_build: Arc::new(|_: &DataFolder, _, _, _, _| Err(InstallError::Cancelled)),
            ask_site: Arc::new(|| Some(200)),
            open_browser: Arc::new(|_| Ok(())),
        };
        change(&mut parts);
        let (sender, screens) = mpsc::channel();
        let launcher = Launcher::start(parts, move |screen| drop(sender.send(screen)))
            .expect("start the launcher");
        Run {
            launcher,
            updates,
            screens,
            last: None,
        }
    }
}

/// No window to choose in opens in these tests.
fn portal() -> Portal {
    #[cfg(target_os = "linux")]
    return Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned());
    #[cfg(not(target_os = "linux"))]
    return Portal::with(|_, _| Ok(None));
}

#[cfg(any(target_os = "linux", windows))]
fn card() -> Card {
    Card {
        name: "A graphics card".to_owned(),
        maker: Maker::Amd,
        kind: CardKind::Own,
        video_memory: 16 << 30,
        driver: Driver {
            id: DriverId::Other,
            name: "a driver".to_owned(),
            version: "1".to_owned(),
            number: [1, 0, 0],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: None,
    }
}

struct Run {
    launcher: Launcher,
    updates: Arc<Updates>,
    screens: mpsc::Receiver<Screen>,
    last: Option<Screen>,
}

impl Run {
    /// The screen shown now, when `wanted` accepts it, or the first one after it that it accepts.
    fn until(&mut self, what: &str, wanted: impl Fn(&Screen) -> bool) -> Screen {
        let end = Instant::now() + WAIT;
        loop {
            if let Some(last) = self.last.as_ref().filter(|last| wanted(last)) {
                return last.clone();
            }
            let left = end.saturating_duration_since(Instant::now());
            match self.screens.recv_timeout(left) {
                Ok(screen) => self.last = Some(screen),
                Err(error) => panic!(
                    "{what}: no such screen ({error}); the last was {:?}",
                    self.last
                ),
            }
        }
    }

    /// Presses CHECK NOW and waits until the Updates page says how the check ended.
    fn checked(&mut self) -> Option<String> {
        self.launcher.handle(Event::CheckUpdates);
        self.until("a check began", |screen| screen.more.updates.checking);
        let screen = self.until("the check ended", |screen| !screen.more.updates.checking);
        let updates = screen.more.updates;
        // Only an answer names its time, and only an answer makes a version the newest there is.
        assert!(!updates.current || updates.checked.is_some());
        updates.news
    }

    fn serial(&self) -> u64 {
        self.updates.with_lists(|lists| lists.current().serial)
    }
}

fn news(screen: &Screen) -> Option<&str> {
    screen.more.updates.news.as_deref()
}

/// Turns the daily check off, so that a check only comes when the test asks for one.
fn without_daily(fixture: &Fixture) {
    let mut settings = fixture.settings();
    settings.daily_update_check = false;
    settings
        .save(&fixture.folders.config)
        .expect("save the settings");
}

/// CHECK NOW asks the person's host, and each way a check ends says its own sentence on the Updates
/// page; only an accepted list counts.
#[test]
fn check_now_says_how_each_check_ended() {
    let host = Host::new();
    let fixture = Fixture::new(list(10), &[host.address()]);
    let foreign = Key::new();
    without_daily(&fixture);
    let mut run = fixture.start();

    // The check is off here: nothing says that another one comes by itself.
    let without_retry = |sentence: &str| sentence.replace(" Retrying tomorrow.", "");
    assert_eq!(run.checked(), Some(without_retry(NO_ANSWER)), "no list");

    host.put_list("sixstar.json", &with_new_preset(list(11)), &foreign);
    assert_eq!(
        run.checked().as_deref(),
        Some(BAD_SIGNATURE),
        "another's key"
    );

    let rubbish = b"{ \"format\": 1 }";
    host.put("sixstar.json", rubbish);
    host.put("sixstar.json.minisig", &fixture.key.sign(rubbish));
    assert_eq!(run.checked(), Some(without_retry(UNREADABLE)), "no list");

    let mut newer = list(11);
    newer["format"] = json!(2);
    host.put_list("sixstar.json", &newer, &fixture.key);
    assert_eq!(run.checked().as_deref(), Some(NEWER_NEEDED), "a newer form");
    assert_eq!(run.serial(), 10, "a refused list counts");

    host.put_list("sixstar.json", &with_new_preset(list(11)), &fixture.key);
    assert_eq!(run.checked().as_deref(), Some(NEW_PRESETS), "a newer list");
    assert_eq!(run.serial(), 11);

    // The clock of the test stands before the check's own time: that is no time ago.
    let just_now = Some("Checked just now");
    assert_eq!(run.checked(), None, "the same list");
    let same = run.until("its time", |screen| screen.more.updates.current);
    assert_eq!(same.more.updates.checked.as_deref(), just_now);

    host.put_list("sixstar.json", &list(9), &fixture.key);
    assert_eq!(run.checked(), None, "an older list");
    let older = run.until("its time", |screen| screen.more.updates.current);
    assert_eq!(older.more.updates.checked.as_deref(), just_now);
    assert_eq!(run.serial(), 11);

    // A later check that nobody could answer takes both back, and still says when it checked.
    host.put_list("sixstar.json", &list(12), &foreign);
    assert_eq!(run.checked().as_deref(), Some(BAD_SIGNATURE));
    let failed = run.until("no answer", |screen| !screen.more.updates.current);
    assert_eq!(failed.more.updates.checked.as_deref(), just_now);
    assert!(
        host.paths().iter().all(|path| path.starts_with("/sixstar")),
        "{:?}",
        host.paths()
    );
}

/// The person's host is asked before the list's own.
#[test]
fn check_now_asks_the_persons_host_before_the_lists() {
    let (own, official) = (Host::new(), Host::new());
    let mut built_in = list(10);
    built_in["hosts"] = json!([official.address()]);
    let fixture = Fixture::new(built_in, &[own.address()]);
    without_daily(&fixture);
    own.put_list("sixstar.json", &with_new_preset(list(12)), &fixture.key);
    official.put_list("sixstar.json", &with_new_preset(list(11)), &fixture.key);
    let mut run = fixture.start();
    assert_eq!(run.checked().as_deref(), Some(NEW_PRESETS));
    assert_eq!(run.serial(), 12);
    assert_eq!(official.paths(), Vec::<String>::new());
}

/// The daily switch starts and stops the running check at once, as Back to recommended does, and is
/// kept for the next start.
#[test]
fn the_daily_switch_reaches_the_running_check() {
    let host = Host::new();
    let fixture = Fixture::new(list(10), &[host.address()]);
    without_daily(&fixture);
    let mut run = fixture.start();
    run.launcher.handle(Event::ShowSection(Section::Updates));
    let shown = run.until("the Updates page", |screen| {
        screen.page == Page::Settings(Section::Updates)
    });
    assert!(!shown.more.updates.daily);
    assert_eq!(host.paths(), Vec::<String>::new(), "asked while off");
    assert!(!run.updates.start_inputs().daily);

    // Nobody checked before, so a check is due as soon as it is on.
    run.launcher.handle(Event::DailyCheck(true));
    let shown = run.until("a daily check", |screen| {
        news(screen).is_some_and(|news| news == NO_ANSWER)
    });
    assert!(shown.more.updates.daily);
    assert!(run.updates.start_inputs().daily);
    assert_ne!(host.paths(), Vec::<String>::new());

    run.launcher.handle(Event::DailyCheck(false));
    run.until("off again", |screen| !screen.more.updates.daily);
    assert!(!run.updates.start_inputs().daily);
    assert!(!fixture.settings().daily_update_check);

    run.launcher.handle(Event::Recommended(Section::Updates));
    run.until("recommended", |screen| screen.more.updates.daily);
    assert!(run.updates.start_inputs().daily);
    drop(run);

    let mut again = fixture.start();
    let shown = again.until("the kept choice", |_| true);
    assert!(shown.more.updates.daily);
    assert!(again.updates.start_inputs().daily);
}

/// A host that is gone says so, with the next try while the daily check is on.
#[test]
fn a_host_that_is_gone_is_tried_again_tomorrow_only_while_the_daily_check_is_on() {
    let fixture = Fixture::new(list(10), &[gone()]);
    let mut run = fixture.start();
    run.until("the first daily check", |screen| {
        news(screen).is_some_and(|news| news == NO_ANSWER)
    });
    run.launcher.handle(Event::DailyCheck(false));
    run.until("the same without the promise", |screen| {
        news(screen).is_some_and(|news| news == "No update server responded.")
    });
}

/// A newer larp is offered beside the one that started last, and the next start uses it only after
/// the person took it.
#[test]
#[cfg(any(target_os = "linux", windows))]
fn a_newer_larp_waits_for_the_persons_click() {
    let host = Host::new();
    let fixture = Fixture::new(with_larp(list(10), "v1.0.0"), &[host.address()]);
    without_daily(&fixture);
    host.put_list("sixstar.json", &with_larp(list(11), "v2.0.0"), &fixture.key);
    let mut run = fixture.start();
    // The larp of the first list started once.
    run.updates.started().expect("keep the versions");
    run.until("the card", |screen| {
        screen.more.updates.larp.as_deref() == Some("v1.0.0")
    });
    // Nothing else is new: the offer itself says how the check ended.
    assert_eq!(run.checked(), None);
    let shown = run.until("the offer", |screen| !screen.more.updates.offers.is_empty());
    let [offer] = &shown.more.updates.offers[..] else {
        panic!("not one offer: {:?}", shown.more.updates.offers);
    };
    assert_eq!(
        (offer.what, offer.version.as_str(), offer.notes.as_str()),
        (
            Offered::Larp,
            "v2.0.0",
            "All shaders compile again, for 10 to 30 minutes."
        )
    );
    assert_eq!(shown.more.updates.larp.as_deref(), Some("v1.0.0"));

    // An answer to another version than the one offered changes nothing, and neither does one that
    // cannot be kept, which says so.
    run.launcher
        .handle(Event::TakeOffer(Offered::Larp, "v1.5.0".to_owned()));
    let blocker = fixture.folders.config.join("updates.json.tmp");
    fs::create_dir_all(blocker.join("in-the-way")).expect("block the save");
    run.launcher
        .handle(Event::TakeOffer(Offered::Larp, "v2.0.0".to_owned()));
    let shown = run.until("not saved", |screen| {
        let offers = &screen.more.updates.offers;
        offers.first().is_some_and(|offer| offer.problem.is_some())
    });
    assert_eq!(
        shown.more.updates.offers[0].problem.as_deref(),
        Some("Couldn't save your answer.")
    );
    assert_eq!(shown.more.updates.larp.as_deref(), Some("v1.0.0"));
    fs::remove_dir_all(&blocker).expect("free the way");
    run.launcher
        .handle(Event::TakeOffer(Offered::Larp, "v2.0.0".to_owned()));
    let shown = run.until("the newer larp", |screen| {
        screen.more.updates.larp.as_deref() == Some("v2.0.0")
    });
    assert_eq!(shown.more.updates.offers, []);

    // Play brings it now. Its download does not come through, and the larp before is the one that
    // starts next, with the newer one on offer again.
    run.until("what Play does", |screen| {
        screen.stage == Stage::Advised("Press Play to install larp (official) v2.0.0.".to_owned())
    });
    run.launcher.handle(Event::Play);
    let shown = run.until("the cancelled setup", |screen| {
        matches!(screen.stage, Stage::Failed(_))
    });
    assert_eq!(shown.more.updates.larp.as_deref(), Some("v1.0.0"));
    assert_eq!(shown.more.updates.offers.len(), 1);
    assert_eq!(
        run.updates.for_start().larp.map(|larp| larp.version),
        Some("v1.0.0".to_owned())
    );
}

/// A newer larp the person took stays taken when Play stops for a mod: nothing of that larp is
/// missing, and the next Play starts it once the mod is mended.
#[test]
#[cfg(target_os = "linux")]
fn a_taken_larp_survives_a_play_that_stops_for_a_mod() {
    let host = Host::new();
    let fixture = Fixture::new(with_larp(list(10), "v1.0.0"), &[host.address()]);
    without_daily(&fixture);
    host.put_list("sixstar.json", &with_larp(list(11), "v2.0.0"), &fixture.key);
    let mut run = fixture.start_with(|parts| {
        // The version Play asks for, then a file nobody of SixStar's put among the mods.
        parts.prepare = |_, files, host, _, _| {
            fs::write(host.person_home.join("asked"), &files.larp.version).expect("note the larp");
            Err(SetupError::Mods(crate::engine::mods::Error::Stray(
                PathBuf::from("notes.txt"),
            )))
        };
    });
    run.updates.started().expect("keep the versions");
    run.until("the card", |screen| {
        screen.more.updates.larp.as_deref() == Some("v1.0.0")
    });
    assert_eq!(run.checked(), None);
    run.until("the offer", |screen| !screen.more.updates.offers.is_empty());
    run.launcher
        .handle(Event::TakeOffer(Offered::Larp, "v2.0.0".to_owned()));
    let play = Stage::Advised("Press Play to install larp (official) v2.0.0.".to_owned());
    run.until("what Play does", |screen| screen.stage == play);

    let asked = fixture.root.path().join("asked");
    for what in ["the first Play", "the next Play"] {
        run.launcher.handle(Event::Play);
        run.until(what, |screen| matches!(screen.stage, Stage::Getting(_)));
        let stopped = run.until(what, |screen| matches!(screen.stage, Stage::Failed(_)));
        assert_eq!(
            fs::read_to_string(&asked).expect("the larp asked for"),
            "v2.0.0",
            "{what}"
        );
        assert_eq!(stopped.more.updates.larp.as_deref(), Some("v2.0.0"));
        assert_eq!(stopped.more.updates.offers, []);
    }
}

/// The offer speaks about larp's official release: with another build chosen, taking it leaves the
/// choice, and nothing says that Play brings it.
#[test]
#[cfg(target_os = "linux")]
fn an_offer_leaves_another_chosen_build_the_one_play_starts() {
    let host = Host::new();
    let fixture = Fixture::new(with_larp(list(10), "v1.0.0"), &[host.address()]);
    without_daily(&fixture);
    let mut settings = fixture.settings();
    settings.build = Some("another".to_owned());
    settings
        .save(&fixture.folders.config)
        .expect("save the settings");
    host.put_list("sixstar.json", &with_larp(list(11), "v2.0.0"), &fixture.key);
    let mut run = fixture.start();
    run.updates.started().expect("keep the versions");
    run.until("the card", |screen| {
        screen.more.updates.larp.as_deref() == Some("v1.0.0")
    });
    run.checked();
    let before = run.until("the offer", |screen| !screen.more.updates.offers.is_empty());
    assert_eq!(before.more.updates.offers[0].what, Offered::Larp);
    assert!(!before.more.updates.offers[0].source_larp);
    run.launcher
        .handle(Event::TakeOffer(Offered::Larp, "v2.0.0".to_owned()));
    let shown = run.until("taken", |screen| {
        screen.more.updates.larp.as_deref() == Some("v2.0.0")
    });
    assert_eq!(
        fixture.settings().build.as_deref(),
        Some("another"),
        "the choice"
    );
    assert_eq!(shown.builds.chosen, before.builds.chosen);
    assert!(
        !matches!(&shown.stage, Stage::Advised(line) if line.starts_with("Press Play to install")),
        "{:?}",
        shown.stage
    );
}

/// An offer taken while a game runs waits for its end: until then the larp of that game is what the
/// versions keep.
#[test]
#[cfg(target_os = "linux")]
fn an_offer_taken_while_a_game_runs_waits_for_its_end() {
    let host = Host::new();
    let fixture = Fixture::new(with_larp(list(10), "v1.0.0"), &[host.address()]);
    without_daily(&fixture);
    host.put_list("sixstar.json", &with_larp(list(11), "v2.0.0"), &fixture.key);
    let mut run = fixture.start();
    run.updates.started().expect("keep the versions");
    run.checked();
    assert_eq!(run.serial(), 11);
    drop(run);

    // A game started outside the window holds the lock of the data folder.
    fs::create_dir_all(&fixture.folders.data).expect("make the data folder");
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(fixture.folders.data.join("game.lock"))
        .expect("open the game's lock");
    lock.lock().expect("hold the game's lock");
    let mut run = fixture.start();
    run.until("the offer", |screen| !screen.more.updates.offers.is_empty());
    run.launcher
        .handle(Event::TakeOffer(Offered::Larp, "v2.0.0".to_owned()));
    let shown = run.until("the answer waits", |screen| {
        let offers = &screen.more.updates.offers;
        offers.first().is_some_and(|offer| offer.waits)
    });
    assert_eq!(shown.more.updates.larp.as_deref(), Some("v1.0.0"));
    drop(lock);
    run.until("the game ended", |screen| {
        screen.more.updates.larp.as_deref() == Some("v2.0.0")
            && screen.more.updates.offers.is_empty()
    });
}

/// A window that was refused beside another one opens on the larp the person took in that one and
/// asks the host they added there.
#[test]
#[cfg(any(target_os = "linux", windows))]
fn a_window_that_waited_uses_the_version_and_the_hosts_the_other_one_left() {
    let (host, other) = (Host::new(), Host::new());
    let fixture = Fixture::new(with_larp(list(10), "v1.0.0"), &[host.address()]);
    without_daily(&fixture);
    host.put_list("sixstar.json", &with_larp(list(11), "v2.0.0"), &fixture.key);
    let mut first = fixture.start();
    first.updates.started().expect("keep the versions");
    first.until("open", |screen| {
        screen.more.updates.larp.as_deref() == Some("v1.0.0")
    });
    let mut second = fixture.start();
    let refused = Stage::Blocked("Another SixStar window is already open.".to_owned());
    second.until("refused", |screen| {
        screen.stage == refused && screen.more.updates.larp.as_deref() == Some("v1.0.0")
    });

    assert_eq!(first.checked(), None);
    first
        .launcher
        .handle(Event::TakeOffer(Offered::Larp, "v2.0.0".to_owned()));
    let is_newer = |screen: &Screen| screen.more.updates.larp.as_deref() == Some("v2.0.0");
    first.until("the newer larp", is_newer);
    drop(first);
    let mut settings = fixture.settings();
    let added = settings.sources.add_host(&other.address());
    added.expect("a host of the test");
    settings
        .save(&fixture.folders.config)
        .expect("save the settings");

    // A child process that another test starts holds a copy of the claims for a moment.
    for _ in 0..100 {
        second.launcher.came_to_front();
        while let Ok(screen) = second.screens.recv_timeout(Duration::from_millis(50)) {
            second.last = Some(screen);
        }
        let last = second.last.as_ref();
        if last.is_some_and(|last| last.stage != refused) {
            break;
        }
    }
    let shown = second.until("what the other window left", |screen| {
        screen.stage != refused && is_newer(screen)
    });
    assert_eq!(shown.more.updates.offers, []);
    assert_eq!(
        second.updates.start_inputs().hosts,
        [host.address(), other.address(), NOBODY.to_owned()]
    );
}

/// What the person took is taken back while the version before is there, so that one starts again.
#[test]
fn a_version_taken_back_is_offered_again() {
    let fixture = Fixture::new(with_larp(list(10), "v1.0.0"), &[]);
    let folder = &fixture.folders.config;
    let updates = |lists| {
        Updates::start(lists, folder, Some(CardMaker::Amd), false, |_| {})
            .expect("the update thread")
    };
    let first = updates(fixture.lists());
    // Before the first start there is nothing to go back to.
    first.say_yes(Part::Proton).expect("say yes");
    first.take_back().expect("take back");
    first.started().expect("keep the versions");
    drop(first);

    let newer = with_larp(list(11), "v2.0.0");
    let text = newer.to_string();
    let mut lists = fixture.lists();
    lists
        .accept(text.as_bytes(), &fixture.key.sign(text.as_bytes()))
        .expect("the newer list");
    let second = updates(lists);
    let larp = |updates: &Updates| updates.for_start().larp.map(|larp| larp.version);
    if larp(&second).is_none() {
        // The built-in list has no larp for this system.
        return;
    }
    assert_eq!(larp(&second).as_deref(), Some("v1.0.0"));
    second.say_yes(Part::Larp).expect("say yes");
    assert_eq!(larp(&second).as_deref(), Some("v2.0.0"));
    assert_eq!(second.offers().len(), 0);
    second.take_back().expect("take back");
    assert_eq!(larp(&second).as_deref(), Some("v1.0.0"));
    assert_eq!(second.offers().len(), 1);
    drop(second);
    assert_eq!(
        larp(&updates(fixture.lists())).as_deref(),
        Some("v1.0.0"),
        "after a restart"
    );
}

/// The newer launcher: announced, downloaded on one click into the download folder, or refused with
/// its sentence, and never brought by itself.
#[test]
fn a_newer_launcher_is_announced_and_downloaded_on_a_click() {
    let host = Host::new();
    let fixture = Fixture::new(list(10), &[host.address()]);
    without_daily(&fixture);
    let mut newer = list(11);
    newer["launcher"] = json!({ "version": "9.0.0", "news": "It flies.", "files": [] });
    host.put_list("sixstar.json", &newer, &fixture.key);
    let mut run = fixture.start();
    run.checked();
    let shown = run.until("the newer launcher", |screen| {
        screen.more.updates.new_launcher.is_some()
    });
    let launcher = shown.more.updates.new_launcher.expect("the launcher");
    assert_eq!(
        (
            launcher.version.as_deref(),
            launcher.news.as_str(),
            launcher.line,
            launcher.failed
        ),
        (
            Some("9.0.0"),
            "No download for this system yet.",
            None,
            false
        )
    );

    let file = |system: &str| {
        json!({
            "system": system,
            "file": {
                "addresses": ["https://127.0.0.1/sixstar-9.0.0"],
                "size": 7,
                "sha256": "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
                "kind": "plain",
            },
        })
    };
    newer["serial"] = json!(12);
    newer["launcher"]["files"] = json!([file("linux"), file("windows"), file("macos")]);
    host.put_list("sixstar.json", &newer, &fixture.key);
    run.checked();
    let offer = LauncherOffer {
        serial: 12,
        version: "9.0.0".to_owned(),
        size: 7,
        sha256: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
            .parse()
            .expect("a SHA-256"),
    };
    let get = LauncherAction::Get(offer.clone());
    let shown = run.until("its file", |screen| {
        screen
            .more
            .updates
            .new_launcher
            .as_ref()
            .is_some_and(|launcher| launcher.action == get)
    });
    let launcher = shown.more.updates.new_launcher.expect("the launcher");
    assert_eq!(
        (launcher.version.as_deref(), launcher.news.as_str()),
        (Some("9.0.0"), "It flies.")
    );
    let downloads: PathBuf = fixture.root.path().join("downloads");
    assert!(!downloads.exists(), "brought without a click");

    // One click starts it, and Cancel stops it: nothing is left to say.
    let now = |screen: &Screen| {
        let launcher = screen.more.updates.new_launcher.as_ref();
        launcher.map(|launcher| (launcher.line.clone(), launcher.action.clone()))
    };
    run.launcher.handle(Event::GetLauncher(offer.clone()));
    run.until("the download", |screen| {
        now(screen) == Some((Some("Downloading: 0%".to_owned()), LauncherAction::Cancel))
    });
    run.launcher.handle(Event::CancelLauncher);
    run.until("cancelled", |screen| {
        now(screen) == Some((None, get.clone()))
    });

    // Nobody answers at its address: the reason stands there, and the button again.
    run.launcher.handle(Event::GetLauncher(offer));
    let shown = run.until("the failed download", |screen| {
        screen
            .more
            .updates
            .new_launcher
            .as_ref()
            .is_some_and(|launcher| launcher.failed)
    });
    let launcher = shown.more.updates.new_launcher.expect("the launcher");
    assert_eq!(
        launcher.line.as_deref(),
        Some("127.0.0.1 is unreachable. Check your network.")
    );
    assert_eq!(launcher.action, get);
}

/// A clear deletes what is left of downloads, so the newer launcher's download and a clear never
/// run side by side: each waits for the other and says so.
#[test]
#[cfg(any(target_os = "linux", windows))]
fn the_newer_launchers_download_and_a_clear_wait_for_each_other() {
    /// Every screen asks the clock, so holding this holds the launcher before its next event.
    static HOLD: Mutex<()> = Mutex::new(());
    fn held_day() -> SystemTime {
        let _until_let_go = HOLD.lock();
        test_day()
    }

    let host = Host::new();
    let mut built_in = list(10);
    let file = |system: &str| {
        json!({
            "system": system,
            "file": {
                "addresses": ["https://127.0.0.1/sixstar-9.0.0"],
                "size": 7,
                "sha256": "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
                "kind": "plain",
            },
        })
    };
    built_in["launcher"] = json!({
        "version": "9.0.0",
        "news": "It flies.",
        "files": [file("linux"), file("windows")],
    });
    let fixture = Fixture::new(built_in, &[host.address()]);
    without_daily(&fixture);
    let log = fixture.folders.data.join("logs/sixstar-run-000001.log");
    let write_log = || {
        fs::create_dir_all(log.parent().expect("a folder")).expect("make the logs folder");
        fs::write(&log, b"a run").expect("write a log");
    };
    write_log();
    let mut run = fixture.start_with(|parts| parts.clock = held_day);
    run.launcher.handle(Event::ShowSection(Section::Storage));
    let is_free = |screen: &Screen| {
        screen.page == Page::Settings(Section::Storage)
            && !screen.storage.counting
            && screen.storage.clearing.is_none()
            && screen.storage.blocked.is_none()
    };
    let shown = |screen: &Screen| {
        let launcher = screen.more.updates.new_launcher.as_ref();
        launcher.map(|launcher| {
            (
                launcher.line.clone(),
                launcher.failed,
                launcher.action.clone(),
            )
        })
    };
    let free = run.until("CLEAR is free", |screen| {
        is_free(screen) && matches!(shown(screen), Some((None, false, LauncherAction::Get(_))))
    });
    let Some((_, _, LauncherAction::Get(offer))) = shown(&free) else {
        unreachable!("waited for it");
    };

    // Both clicks wait in line before the clear begins, so its end comes after the second.
    let held = HOLD.lock();
    run.launcher.handle(Event::StartMaximized(true));
    run.launcher.handle(Event::ClearStorage(StorageClear::Logs));
    run.launcher.handle(Event::GetLauncher(offer.clone()));
    drop(held);
    let clearing = run.until("the clear", |screen| screen.storage.clearing.is_some());
    assert_eq!(
        shown(&clearing),
        Some((
            Some(words::LAUNCHER_WAITS.to_owned()),
            false,
            LauncherAction::None
        ))
    );
    // Nobody answers at its address, and the tries of a download take seconds.
    let cleared = run.until("the end of the clear", |screen| {
        screen.storage.clearing.is_none()
    });
    assert_eq!(
        shown(&cleared),
        Some((None, false, LauncherAction::Get(offer.clone()))),
        "a download began beside the clear"
    );
    assert!(!log.exists());

    run.until("CLEAR is free again", is_free);
    write_log();
    run.launcher.handle(Event::GetLauncher(offer));
    let busy = run.until("the download", |screen| {
        shown(screen).is_some_and(|(_, _, action)| action == LauncherAction::Cancel)
    });
    assert_eq!(busy.storage.blocked.as_deref(), Some(words::STORAGE_BUSY));
    run.launcher.handle(Event::ClearStorage(StorageClear::Logs));
    run.launcher.handle(Event::CancelLauncher);
    run.until("the end of the download", is_free);
    assert!(log.exists(), "a clear began beside the download");
}

/// U8: a damaged kept list at the start says so on the Updates page and keeps the built-in list.
#[test]
fn a_damaged_kept_list_says_so_on_the_updates_page() {
    let host = Host::new();
    let fixture = Fixture::new(list(10), &[host.address()]);
    without_daily(&fixture);
    fs::write(fixture.folders.config.join("list.json"), b"not a list")
        .expect("write a damaged kept list");
    let mut run = fixture.start();
    let shown = run.until("the damaged list's sentence", |screen| {
        news(screen).is_some_and(|news| news.lines().any(|line| line == UPDATES_DAMAGED))
    });
    assert_eq!(shown.page, Page::Main);
    assert_eq!(run.serial(), 10);
}

/// U10: a newer list whose preset names a setting this launcher does not know says so on the
/// Updates page, and the rest of the list still counts.
#[test]
fn an_unknown_setting_in_a_new_list_says_a_newer_sixstar_is_needed() {
    let host = Host::new();
    let fixture = Fixture::new(list(10), &[host.address()]);
    without_daily(&fixture);
    let mut newer = list(11);
    newer["presets"][0]["settings"]
        .as_array_mut()
        .expect("the preset's settings")
        .push(json!({"name": "LARP_FUTURE", "value": "1", "source": "larp"}));
    host.put_list("sixstar.json", &newer, &fixture.key);
    let mut run = fixture.start();
    run.checked();
    run.until("the unknown setting's sentence", |screen| {
        news(screen).is_some_and(|news| news.lines().any(|line| line == UNKNOWN_SETTINGS))
    });
    assert_eq!(run.serial(), 11, "the rest of the list counts");
}
