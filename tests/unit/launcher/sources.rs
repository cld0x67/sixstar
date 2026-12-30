//! The Sources page in the launcher's thread: the download addresses and list hosts it shows and
//! saves, and "Back to recommended" which leaves the own builds alone.

use std::fs;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::super::{CheckRun, Message, Parts, Worker};
use crate::engine::builds;
use crate::engine::fetch;
use crate::engine::find;
use crate::engine::hardware::{Needs, Report, Sandbox, SystemFacts};
use crate::engine::launch;
use crate::engine::list::{Build, Lists};
use crate::engine::setup::{self, Files, Host, Ready, SetupError};
use crate::engine::state::{DataFolder, Folders, Settings, SourcePart};
use crate::engine::update::Updates;
use crate::ui::launcher::{test_day, test_person};
use crate::ui::portal::Portal;
use crate::ui::screen::{Event, Screen, Section};

const WAIT: Duration = Duration::from_secs(20);

fn updates(config: &std::path::Path) -> Arc<Updates> {
    let mut list: serde_json::Value =
        serde_json::from_str(include_str!("../../../src/engine/list/built-in.json"))
            .expect("the built-in list");
    list["hosts"] = serde_json::json!(["https://127.0.0.1/"]);
    let key = Lists::open(config).trusted_key().to_owned();
    let lists = Lists::open_from(config, &key, &list.to_string()).expect("the list");
    Arc::new(Updates::start(lists, config, None, false, |_| {}).expect("the update thread"))
}

fn cancelled_prepare(
    _: &DataFolder,
    _: &Files,
    _: &Host,
    _: &fetch::Cancel,
    _: &mut dyn FnMut(setup::Event),
) -> Result<Ready, SetupError> {
    Err(SetupError::Cancelled)
}

/// A worker driven on the test's own thread, with its own settings folder and data folder.
struct Direct {
    worker: Worker,
    messages: mpsc::Receiver<Message>,
    folders: Folders,
    _root: tempfile::TempDir,
}

impl Direct {
    fn start() -> Self {
        let root = tempfile::tempdir().expect("a test folder");
        let game = root.path().join("game");
        fs::create_dir_all(&game).expect("make the game folder");
        fs::write(game.join("game.exe"), b"MZ").expect("write the game's exe");
        fs::write(game.join(find::CONFIG_FILE), b"<config/>").expect("write the game's config");
        let folders = Folders {
            config: root.path().join("config"),
            data: root.path().join("data"),
        };
        let mut settings = Settings::default();
        settings.game_folder = Some(game.clone());
        settings.game_exe = Some(game.join("game.exe"));
        settings.save(&folders.config).expect("save the settings");
        let updates = updates(&folders.config);
        let (sender, messages) = mpsc::channel();
        let parts = Parts {
            folders: Ok(folders.clone()),
            home: Some(root.path().to_owned()),
            portal: Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned()),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            look: Arc::new(|_, _| None),
            check: Arc::new(|_: &Needs| Report {
                cards: Vec::new(),
                card: None,
                wayland: None,
                memory: None,
                threads: None,
                display: None,
                system: SystemFacts::default(),
                problems: Vec::new(),
            }),
            trial: Arc::new(|| Sandbox::Works),
            log: Arc::new(|_: &str| {}),
            prepare: cancelled_prepare,
            reset: |_, _, _, _, _| Err(SetupError::Cancelled),
            winecfg: |_, _, _, _, _, _| Err(SetupError::Cancelled),
            start: |_, _, _| Err(launch::StartError::AlreadyRunning),
            updates: Some(Arc::clone(&updates)),
            update_events: None,
            clock: test_day,
            download_folder: None,
            person: test_person(),
            look_up: Arc::new(
                |_: &Build, _: &fetch::Cancel| -> Result<builds::Release, builds::LookupError> {
                    Err(builds::LookupError::Cancelled)
                },
            ),
            install_build: Arc::new(
                |_: &DataFolder,
                 _: &Build,
                 _: &builds::Release,
                 _: &fetch::Cancel,
                 _: &mut dyn FnMut(fetch::Progress)| {
                    Err(builds::InstallError::Cancelled)
                },
            ),
            ask_site: Arc::new(|| Some(200)),
            open_browser: Arc::new(|_| Ok(())),
        };
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        worker.check = CheckRun::Running;
        Self {
            worker,
            messages,
            folders,
            _root: root,
        }
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.folders.config).settings
    }

    fn pump(&mut self, what: &str, wanted: impl Fn(&Screen) -> bool) -> Screen {
        let end = Instant::now() + WAIT;
        loop {
            self.worker.show();
            if wanted(&self.worker.screen) {
                return self.worker.screen.clone();
            }
            let left = end.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "{what}: {:?}", self.worker.screen);
            let message = self
                .messages
                .recv_timeout(left)
                .unwrap_or_else(|error| panic!("{what}: no message ({error})"));
            match message {
                Message::BuildsSeen(look, seen) => self.worker.builds_seen(look, seen),
                Message::BuildsChecked(check) => self.worker.builds_checked(check),
                Message::Checked(report, downloads) => {
                    self.worker.checked(report, downloads);
                }
                Message::StorageCleared(number, result) => {
                    self.worker.storage_cleared(number, result);
                }
                Message::Job(number, told) => self.worker.told(number, told),
                Message::ChangesChecked(number, key, opened) => {
                    self.worker.changes_checked(number, &key, opened);
                }
                _ => panic!("{what}: a message this test does not feed"),
            }
        }
    }
}

#[test]
fn addresses_and_hosts_are_added_removed_shown_and_saved() {
    let mut direct = Direct::start();
    direct.worker.event(Event::AddSourceAddress(
        SourcePart::Larp,
        "https://larp.example/larp.zip".to_owned(),
    ));
    direct.worker.event(Event::AddSourceHost(
        "https://host.example/list/".to_owned(),
    ));
    let shown = direct.pump("the address and host saved", |screen| {
        screen.more.sources.rows.iter().any(|row| {
            row.added
                .contains(&"https://larp.example/larp.zip".to_owned())
        }) && screen
            .more
            .sources
            .rows
            .iter()
            .any(|row| row.added.contains(&"https://host.example/list/".to_owned()))
    });
    assert!(shown.more.sources.changed);
    // The Sources row still names larp (official) first, and its row is not the link row.
    let larp_row = shown
        .more
        .sources
        .rows
        .iter()
        .find(|row| row.kind == crate::ui::screen::SourceKind::Larp)
        .expect("the larp row");
    assert_eq!(larp_row.name, "larp (official)");
    assert!(
        larp_row
            .added
            .contains(&"https://larp.example/larp.zip".to_owned())
    );
    let saved = direct.settings();
    assert_eq!(
        saved.sources.addresses(SourcePart::Larp),
        ["https://larp.example/larp.zip"]
    );
    assert_eq!(saved.sources.hosts(), ["https://host.example/list/"]);
    assert!(
        saved
            .sources
            .valid_addresses(SourcePart::Larp)
            .next()
            .is_some()
    );
    // A bad address changes nothing.
    let before = direct.settings().sources;
    direct.worker.event(Event::AddSourceAddress(
        SourcePart::Proton,
        "http://bad.example/x".to_owned(),
    ));
    direct
        .worker
        .event(Event::AddSourceHost("https://host.example/list".to_owned()));
    assert_eq!(direct.settings().sources, before);
    // Removing one takes that one.
    direct.worker.event(Event::RemoveSourceAddress(
        SourcePart::Larp,
        "https://larp.example/larp.zip".to_owned(),
    ));
    direct.worker.event(Event::RemoveSourceHost(
        "https://host.example/list/".to_owned(),
    ));
    // The pump waits for a screen whose rows are empty of what was added.
    let end = Instant::now() + WAIT;
    loop {
        direct.worker.show();
        let empty = direct
            .worker
            .screen
            .more
            .sources
            .rows
            .iter()
            .all(|row| row.added.is_empty());
        if empty {
            break;
        }
        assert!(Instant::now() < end, "the rows did not clear");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(direct.settings().sources.is_recommended());
    assert!(!direct.worker.screen.more.sources.changed);
}

#[test]
fn resetting_sources_clears_addresses_and_hosts_and_keeps_own_builds() {
    let mut direct = Direct::start();
    direct.worker.event(Event::AddSourceAddress(
        SourcePart::Larp,
        "https://larp.example/larp.zip".to_owned(),
    ));
    direct.worker.event(Event::AddSourceHost(
        "https://host.example/list/".to_owned(),
    ));
    direct.pump("the address saved", |screen| screen.more.sources.changed);
    direct
        .worker
        .more
        .own_builds
        .add("https://forge.example/maker/larp", true);
    direct.worker.event(Event::Recommended(Section::Sources));
    let screen = direct.pump("the sources reset", |screen| !screen.more.sources.changed);
    assert_eq!(screen.more.unsaved, None);
    let saved = direct.settings();
    assert!(saved.sources.is_recommended());
    assert!(
        saved
            .own_builds
            .find_repository("https://forge.example/maker/larp")
            .is_some(),
        "own builds stay on a Sources reset"
    );
}

#[test]
fn every_sources_change_leaves_its_spot_and_a_locked_page_changes_nothing() {
    let mut direct = Direct::start();
    direct.worker.event(Event::AddSourceHost(
        "https://host.example/list/".to_owned(),
    ));
    let screen = direct.pump("the host saved", |screen| screen.more.sources.changed);
    assert_eq!(screen.more.unsaved, None);
    assert!(screen.more.sources.locked.is_none());
    // Without the state no source event changes the settings.
    direct.worker.state = None;
    let before = direct.settings().sources;
    direct.worker.event(Event::AddSourceAddress(
        SourcePart::Larp,
        "https://larp.example/larp.zip".to_owned(),
    ));
    assert_eq!(direct.settings().sources, before);
}
