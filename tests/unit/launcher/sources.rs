//! The larp's source in the launcher's thread: its look and its offer, its confirmation before a
//! download, an answer for an old link, Check now, and the download addresses and hosts.

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use super::{LookState, SourceDoor};
use crate::engine::builds::tests::{Answer, Forge};
use crate::engine::builds::{self, LookupError};
use crate::engine::fetch;
use crate::engine::find;
use crate::engine::hardware::{Needs, Report, Sandbox, SystemFacts};
use crate::engine::launch;
use crate::engine::list::{Build, Lists};
use crate::engine::setup::{self, Files, Host, Ready, SetupError};
use crate::engine::state::{DataFolder, Folders, Settings, SourcePart};
use crate::engine::update::{Checked, Event as UpdateEvent, Updates};
use crate::ui::launcher::{CheckRun, Message, Parts, Worker};
use crate::ui::portal::Portal;
use crate::ui::screen::{
    BuildOffer, BuildRef, BuildSource, Event, Offered, Page, Screen, Section, Slot, SourceKind,
    Stage, StorageClear,
};

const WAIT: Duration = Duration::from_secs(20);
const DATE: &str = "2026-12-13T03:38:44Z";
const DATE_LATER: &str = "2026-12-14T03:38:44Z";
const DATE_LATEST: &str = "2026-12-15T03:38:44Z";
const LINK: &str = "https://forge.example/maker/larp";
const OTHER: &str = "https://forge.example/maker/other";

/// A larp package of the test's own: `bin/larp.exe` at its top.
fn larp_zip(payload: &[u8]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().unix_permissions(0o644);
    archive
        .start_file("bin/larp.exe", options)
        .expect("pack the executable");
    archive.write_all(payload).expect("write the executable");
    archive.finish().expect("end the archive").into_inner()
}

/// The release list path a larp build's lookup asks, as the test's door shows it.
fn larp_releases_path(repository: &str) -> String {
    let (host, rest) = repository
        .strip_prefix("https://")
        .expect("an https repository")
        .split_once('/')
        .expect("owner and name");
    if host == "github.com" {
        format!("/api.github.com/repos/{rest}/releases?per_page=30")
    } else {
        format!("/{host}/api/v1/repos/{rest}/releases?limit=30")
    }
}

/// One asset served at `/files/<name>` by `forge`.
fn served(forge: &Forge, name: &str, bytes: &[u8], id: u64, time: &str) -> Value {
    forge.put(&format!("/files/{name}"), Answer::File(bytes.to_vec()));
    json!({
        "id": id,
        "name": name,
        "size": bytes.len() as u64,
        "browser_download_url": forge.address(&format!("/files/{name}")),
        "download_count": 3,
        "updated_at": time,
        "created_at": time,
    })
}

/// The eight files larp's releases carry, as the lookup reads them.
fn larp_assets(forge: &Forge, zip: &[u8]) -> Vec<Value> {
    larp_assets_of(forge, zip, 7, DATE)
}

/// The same files with the asset id and time the API gives them.
fn larp_assets_of(forge: &Forge, zip: &[u8], id: u64, time: &str) -> Vec<Value> {
    let full = [
        "larp-v1.3.1-linux-linux-FULL.zip",
        "larp-v1.3.1-windows-FULL.zip",
        "larp-v1.3.1-amd-windows-amd-FULL.zip",
        "larp-v1.3.1-arc-windows-arc-FULL.zip",
    ];
    let mut assets: Vec<Value> = full
        .iter()
        .map(|name| served(forge, name, zip, id, time))
        .collect();
    for name in [
        "larp-v1.3.1-linux-linux-UPDATE.zip",
        "larp-v1.3.1-windows-UPDATE.zip",
        "larp-v1.3.1-macos-FULL.zip",
        "SHA256SUMS.txt",
    ] {
        assets.push(served(forge, name, b"not the larp", id + 1, time));
    }
    assets
}

fn release_of(tag: &str, published: &str, assets: &[Value]) -> Value {
    json!({
        "id": 1,
        "tag_name": tag,
        "name": format!("larp {tag}"),
        "draft": false,
        "prerelease": false,
        "published_at": published,
        "created_at": published,
        "assets": assets,
    })
}

fn updates(config: &Path) -> Arc<Updates> {
    let mut list: Value =
        serde_json::from_str(include_str!("../../../src/engine/list/built-in.json"))
            .expect("the built-in list");
    list["hosts"] = json!(["https://127.0.0.1/"]);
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
    updates: Arc<Updates>,
    folders: Folders,
    checks: Arc<AtomicUsize>,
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
        let checks = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&checks);
        let parts = Parts {
            folders: Ok(folders.clone()),
            home: Some(root.path().to_owned()),
            portal: Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned()),
            exe_from_folder: find::exe_from_folder,
            folder_from_exe: find::folder_from_exe,
            check: Arc::new(move |_: &Needs| {
                counted.fetch_add(1, Ordering::SeqCst);
                Report {
                    cards: Vec::new(),
                    card: None,
                    wayland: None,
                    memory: None,
                    threads: None,
                    display: None,
                    system: SystemFacts::default(),
                    problems: Vec::new(),
                }
            }),
            trial: Arc::new(|| Sandbox::Works),
            log: Arc::new(|_: &str| {}),
            prepare: cancelled_prepare,
            reset: |_, _, _, _, _| Err(SetupError::Cancelled),
            winecfg: |_, _, _, _, _, _| Err(SetupError::Cancelled),
            start: |_, _, _| Err(launch::StartError::AlreadyRunning),
            updates: Some(Arc::clone(&updates)),
            update_events: None,
            clock: crate::ui::launcher::test_day,
            download_folder: None,
            person: crate::ui::launcher::test_person(),
            look_up: Arc::new(
                |_: &Build, _: &fetch::Cancel| -> Result<builds::Release, LookupError> {
                    Err(LookupError::Cancelled)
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
        };
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        worker.check = CheckRun::Running;
        Self {
            worker,
            messages,
            updates,
            folders,
            checks,
            _root: root,
        }
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.folders.config).settings
    }

    fn data(&self) -> std::path::PathBuf {
        self.worker.data_folder().expect("the data folder")
    }

    /// Feeds the worker what its threads send until its screen passes `wanted`.
    fn pump(&mut self, what: &str, wanted: impl Fn(&Screen) -> bool) -> Screen {
        self.wait_worker(what, |worker| wanted(&worker.screen))
    }

    /// Feeds the worker what its threads send until what it holds passes `wanted`.
    fn wait_worker(&mut self, what: &str, wanted: impl Fn(&Worker) -> bool) -> Screen {
        let end = Instant::now() + WAIT;
        loop {
            self.worker.show();
            if wanted(&self.worker) {
                return self.worker.screen.clone();
            }
            let left = end.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "{what}: the last screen was {:?}",
                self.worker.screen
            );
            let message = self
                .messages
                .recv_timeout(left)
                .unwrap_or_else(|error| panic!("{what}: no message ({error})"));
            match message {
                Message::SourceLooked(number, repository, target, answer) => {
                    self.worker
                        .source_looked(number, repository, target, answer);
                }
                Message::BuildWorked(number, worked) => self.worker.build_worked(number, worked),
                Message::BuildsSeen(look, seen) => self.worker.builds_seen(look, seen),
                Message::LookedUp(check, id, repository, answer) => {
                    self.worker.looked_up(check, id, &repository, answer);
                }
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

/// A repository with one release of a larp zip, and the door to it.
fn forge_with(tag: &str, payload: &[u8]) -> (Forge, Vec<u8>) {
    let forge = Forge::start();
    let zip = larp_zip(payload);
    let assets = larp_assets(&forge, &zip);
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of(tag, DATE, &assets)]).to_string()),
    );
    (forge, zip)
}

fn door(forge: &Forge) -> SourceDoor {
    SourceDoor {
        pace: forge.pace(),
        conduct: forge.conduct(),
    }
}

#[test]
fn the_link_looks_up_offers_installs_and_chooses_the_window_start() {
    let (forge, zip) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    let saved = direct.pump("the link saved", |screen| {
        screen.more.sources.repository.as_deref() == Some(LINK)
    });
    assert!(saved.more.sources.changed);
    assert!(
        saved.more.sources.unchecked,
        "the next start uses the link's larp, installed or not"
    );
    assert_eq!(
        saved.more.updates.larp_source.as_deref(),
        Some("From forge.example/maker/larp")
    );
    let on_disk = direct.settings();
    let build = builds::larp_build(LINK).expect("the link's build");
    assert_eq!(on_disk.sources.valid_larp_repository(), Some(LINK));
    assert!(builds::larp_confirmed(&on_disk, &build));

    // The window's Play asks the same rule as the commands: nothing installed yet refuses.
    let data = direct.data();
    let error = direct
        .worker
        .start_files(&direct.updates, &direct.worker.more, &data)
        .expect_err("the link's larp is not installed yet");
    assert!(matches!(error, builds::StartError::LarpNotInstalled { .. }));

    // The repository answered: the card and the offer carry its release and size.
    let offered = direct.pump("the offer", |screen| {
        screen
            .builds
            .cards
            .first()
            .is_some_and(|card| card.source == BuildSource::Link && card.offer.is_some())
    });
    let card = &offered.builds.cards[0];
    assert_eq!(card.id, BuildRef::Official);
    assert_eq!(card.name, "larp (forge.example/maker)");
    assert_eq!(card.line, "Not checked against SixStar's signed list.");
    assert!(!card.installed);
    assert!(!card.ask_first);
    let card_offer = card.offer.as_ref().expect("the card's offer");
    assert_eq!(
        (card_offer.version.as_str(), card_offer.size),
        ("v1.3.1", zip.len() as u64)
    );
    assert_eq!(offered.more.sources.line, "Not downloaded yet");
    assert_eq!(offered.more.sources.problem, None);
    assert_eq!(offered.more.updates.larp.as_deref(), Some("Not installed"));
    let offer = offered
        .more
        .updates
        .offers
        .first()
        .expect("the custom offer");
    assert_eq!(offer.what, Offered::Larp);
    assert_eq!(offer.version, "v1.3.1");
    assert_eq!(offer.size, zip.len() as u64);
    assert_eq!(
        offer.sentence,
        "larp from forge.example/maker/larp is available (v1.3.1)!"
    );
    assert!(offer.source_larp);
    assert!(!offer.cancels);
    assert!(!offer.waits);
    assert_eq!(offer.notes, "");
    assert_eq!(offer.problem, None);

    // Taking the offer downloads it; the installed larp then stands on the card and the start.
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    let installed = direct.pump("the larp installed", |screen| {
        screen
            .builds
            .cards
            .first()
            .is_some_and(|card| card.installed && card.offer.is_none())
            && screen.more.sources.line == "v1.3.1 installed"
    });
    assert!(
        installed
            .more
            .updates
            .offers
            .iter()
            .all(|offer| offer.what != Offered::Larp),
        "no larp offer stands after the install"
    );
    assert_eq!(installed.more.updates.larp.as_deref(), Some("v1.3.1"));
    assert_eq!(installed.more.sources.problem, None);
    assert!(!installed.builds.cards[0].installed || installed.builds.cards[0].can_start());
    let files = direct
        .worker
        .start_files(&direct.updates, &direct.worker.more, &data)
        .expect("the link's larp starts");
    assert_eq!(
        files.build.as_ref().map(|build| build.version.as_str()),
        Some("v1.3.1")
    );
    // The copied report names the larp's version and says it is not the official release, so a
    // crash of the link's larp is never read as the official larp's, and leaves the link out.
    let (_, _, run) = direct.worker.planned(&files, &direct.updates);
    assert_eq!(run.larp, "larp (forge.example/maker) v1.3.1");
    assert!(run.report_larp.contains("v1.3.1"));
    assert_ne!(run.report_larp, files.larp.version);
    assert!(!run.report_larp.contains("forge.example"));
    assert!(!run.report_larp.contains("maker/larp"));
    assert_eq!(
        builds::larp_in_use(&direct.worker.more, &data).map(|(_, installed)| installed.version),
        Some("v1.3.1".to_owned())
    );
    assert!(installed.more.sources.unchecked);
    let installed_larp = builds::installed(&data, &build).expect("the link's larp on disk");
    assert_eq!(
        direct.worker.larp_build_name(&installed_larp, &data),
        "larp (forge.example/maker)",
        "the run's steps name the link's larp by its host and owner"
    );
    // The separate-saves switch names the larp that runs, and the saves view resets when the
    // source switches.
    direct.worker.show();
    let request = direct.worker.screen.saves.request;
    assert_eq!(
        direct.worker.screen.saves.build,
        "larp (forge.example/maker)"
    );
    direct.worker.event(Event::ClearLarpSource);
    direct.worker.show();
    assert_eq!(direct.worker.screen.saves.build, "larp (official)");
    assert_ne!(
        direct.worker.screen.saves.request, request,
        "the saves view was not reset for the source now in use"
    );
}

/// The bytes of a larp zip, all below 0x80: a stand-in can hand them over late as a text body.
fn ascii_zip() -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffff_u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    let payload = b"AABC";
    let crc = crc32(payload);
    assert!(
        crc.to_le_bytes().iter().all(|byte| *byte < 0x80),
        "the zip's CRC breaks the ASCII body"
    );
    let name = b"bin/larp.exe";
    let length = u32::try_from(payload.len()).expect("a short payload");
    let mut zip = Vec::new();
    zip.extend_from_slice(b"PK\x03\x04");
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&crc.to_le_bytes());
    zip.extend_from_slice(&length.to_le_bytes());
    zip.extend_from_slice(&length.to_le_bytes());
    zip.extend_from_slice(
        &u16::try_from(name.len())
            .expect("a short name")
            .to_le_bytes(),
    );
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(name);
    zip.extend_from_slice(payload);
    let central = zip.len();
    zip.extend_from_slice(b"PK\x01\x02");
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&crc.to_le_bytes());
    zip.extend_from_slice(&length.to_le_bytes());
    zip.extend_from_slice(&length.to_le_bytes());
    zip.extend_from_slice(
        &u16::try_from(name.len())
            .expect("a short name")
            .to_le_bytes(),
    );
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes());
    zip.extend_from_slice(name);
    let central_length = zip.len() - central;
    zip.extend_from_slice(b"PK\x05\x06");
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&1u16.to_le_bytes());
    zip.extend_from_slice(&1u16.to_le_bytes());
    zip.extend_from_slice(
        &u32::try_from(central_length)
            .expect("a short directory")
            .to_le_bytes(),
    );
    zip.extend_from_slice(
        &u32::try_from(central)
            .expect("a short archive")
            .to_le_bytes(),
    );
    zip.extend_from_slice(&0u16.to_le_bytes());
    assert!(zip.iter().all(|byte| *byte < 0x80));
    zip
}

/// A chosen build of the signed list starts instead of the link's larp: neither the permanent
/// line nor the link's own offer stands, until the choice goes.
#[test]
fn a_chosen_build_leaves_the_link_out_of_the_mark_and_the_offers() {
    let (forge, _zip) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    let offered = direct.pump("the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.source_larp && offer.version == "v1.3.1")
    });
    assert!(offered.more.sources.unchecked);
    direct.worker.more.build = Some("fast".to_owned());
    direct.worker.show();
    let chosen = direct.worker.screen.clone();
    assert!(
        !chosen.more.sources.unchecked,
        "a chosen build leaves no permanent line"
    );
    assert!(chosen.more.updates.larp_source.is_none());
    assert!(
        chosen
            .more
            .updates
            .offers
            .iter()
            .all(|offer| !offer.source_larp),
        "the link's offer stands under a chosen build"
    );
    direct.worker.more.build = None;
    direct.worker.show();
    assert!(direct.worker.screen.more.sources.unchecked);
    assert!(
        direct
            .worker
            .screen
            .more
            .updates
            .offers
            .iter()
            .any(|offer| offer.source_larp),
        "the link's offer comes back"
    );
}

/// A cancelled first download says nothing is installed; a cancelled update says the larp
/// installed before keeps working.
#[test]
fn a_cancelled_download_says_whether_a_larp_was_installed_before() {
    let forge = Forge::start();
    let zip = ascii_zip();
    let body = String::from_utf8(zip.clone()).expect("the zip is ASCII");
    let assets = larp_assets_of(&forge, &zip, 7, DATE);
    forge.put(
        "/files/larp-v1.3.1-linux-linux-FULL.zip",
        Answer::Late(Duration::from_millis(800), body.clone()),
    );
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of("v1.3.1", DATE, &assets)]).to_string()),
    );
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    let not_installed = "The larp from forge.example/maker/larp isn't installed yet. Install it on \
                         the Builds page.";
    let data = direct.data();
    let build = builds::larp_build(LINK).expect("the link's build");
    let never = "The download of larp (forge.example/maker/larp) was cancelled. Nothing is \
                 installed yet.";
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    // No look starts beside the install of the same link.
    direct.worker.source_check_begun();
    assert!(
        direct.worker.larp_source.look.is_none(),
        "a look started beside the link's install"
    );
    assert!(direct.worker.larp_source.look_wanted);
    direct.worker.cancel_build();
    let cancelled = direct.pump("the first cancel", |screen| {
        screen.more.sources.problem.as_deref() == Some(never)
    });
    assert!(builds::installed(&data, &build).is_none());
    // The line beside Play says what the next start does after the cancel too.
    assert_eq!(
        direct.worker.start_refusal(),
        Some(Stage::Failed(not_installed.to_owned()))
    );
    assert_eq!(
        cancelled
            .more
            .updates
            .offers
            .first()
            .and_then(|offer| offer.problem.as_deref()),
        Some(never)
    );
    // The cancelled install asks the repository anew: the row says so while that look runs, and
    // ends at what is installed once it has answered.
    assert_eq!(
        cancelled.more.sources.line, "Checking the repository…",
        "the cancelled install did not ask the repository anew"
    );
    let checked = direct.wait_worker("the look after the cancel", |worker| {
        worker
            .larp_source
            .look
            .as_ref()
            .is_none_or(|look| !matches!(look.state, LookState::Running(_)))
    });
    assert_eq!(checked.more.sources.line, "Not downloaded yet");
    assert_eq!(
        direct.worker.start_refusal(),
        Some(Stage::Failed(not_installed.to_owned()))
    );

    // The first download whole.
    forge.put(
        "/files/larp-v1.3.1-linux-linux-FULL.zip",
        Answer::File(zip.clone()),
    );
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    direct.pump("the first install", |screen| {
        screen.more.sources.line == "v1.3.1 installed"
    });
    // The install's end asks the repository anew; let that look go before the release changes.
    direct.wait_worker("the look after the install", |worker| {
        worker
            .larp_source
            .look
            .as_ref()
            .is_none_or(|look| !matches!(look.state, LookState::Running(_)))
    });
    direct.worker.end_source_look(false);

    // A newer release, cancelled halfway: the larp installed before keeps working.
    let newer = larp_assets_of(&forge, &zip, 9, DATE_LATER);
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of("v1.3.2", DATE_LATER, &newer)]).to_string()),
    );
    forge.put(
        "/files/larp-v1.3.1-linux-linux-FULL.zip",
        Answer::Late(Duration::from_millis(800), body),
    );
    direct.worker.source_check_begun();
    direct.pump("the newer offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.2")
    });
    let keeps = "The download of larp (forge.example/maker/larp) was cancelled. The larp you have \
                 keeps working.";
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.2".to_owned()));
    direct.worker.cancel_build();
    let cancelled = direct.pump("the update cancel", |screen| {
        screen.more.sources.problem.as_deref() == Some(keeps)
    });
    assert_eq!(
        cancelled
            .more
            .updates
            .offers
            .first()
            .and_then(|offer| offer.problem.as_deref()),
        Some(keeps)
    );
    assert_eq!(
        builds::larp_in_use(&direct.worker.more, &data).map(|(_, installed)| installed.version),
        Some("v1.3.1".to_owned())
    );
}

/// F4: a damaged larp is neither installed nor absent: the Sources row and the Updates row say
/// its files are missing or changed, the card offers a fresh install to repair it, and a cancelled
/// repair says the larp still has to be installed again.
#[test]
fn a_damaged_larp_says_so_and_a_cancelled_repair_says_it_still_must_be_installed() {
    let forge = Forge::start();
    let zip = ascii_zip();
    let body = String::from_utf8(zip.clone()).expect("the zip is ASCII");
    let assets = larp_assets_of(&forge, &zip, 7, DATE);
    forge.put(
        "/files/larp-v1.3.1-linux-linux-FULL.zip",
        Answer::File(zip.clone()),
    );
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of("v1.3.1", DATE, &assets)]).to_string()),
    );
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    direct.pump("the first install", |screen| {
        screen
            .builds
            .cards
            .first()
            .is_some_and(|card| card.installed && card.offer.is_none())
    });
    let data = direct.data();
    let build = builds::larp_build(LINK).expect("the link's build");
    let program = data
        .join(format!("tools/maker-{}", builds::Source::of(&build).key()))
        .join("v1.3.1/files/bin/larp.exe");
    let mut bytes = fs::read(&program).expect("the larp's program");
    bytes.push(b'x');
    fs::write(&program, bytes).expect("write another size");
    assert!(
        builds::installed(&data, &build).is_some_and(|installed| installed.damaged),
        "the larp is damaged"
    );
    direct.worker.look_at_builds();
    direct.worker.source_check_begun();
    let damaged = direct.pump("the damaged larp and its repair", |screen| {
        screen
            .builds
            .cards
            .first()
            .is_some_and(|card| card.offer.as_ref().is_some_and(|offer| offer.repair))
    });
    assert!(
        damaged.more.sources.line.contains("missing or changed"),
        "the Sources row says the files are missing or changed: {}",
        damaged.more.sources.line
    );
    assert!(
        !damaged.more.sources.line.contains("installed"),
        "a damaged larp is not called installed: {}",
        damaged.more.sources.line
    );
    assert!(
        damaged
            .more
            .updates
            .larp
            .as_deref()
            .is_some_and(|larp| larp.contains("missing or changed")),
        "the Updates row says the files are missing or changed: {:?}",
        damaged.more.updates.larp
    );
    let card = &damaged.builds.cards[0];
    assert_eq!(card.source, BuildSource::Link);
    assert_eq!(card.version.as_deref(), Some("v1.3.1"));
    assert!(card.installed);
    assert_eq!(
        card.offer,
        Some(BuildOffer {
            version: "v1.3.1".to_owned(),
            size: zip.len() as u64,
            repair: true,
            changed: false,
        })
    );

    // A repair that is cancelled says the larp still has to be installed again.
    forge.put(
        "/files/larp-v1.3.1-linux-linux-FULL.zip",
        Answer::Late(Duration::from_millis(800), body),
    );
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    direct.worker.cancel_build();
    let cancelled = direct.pump("the cancelled repair", |screen| {
        screen.more.sources.problem.is_some()
    });
    let problem = cancelled
        .more
        .sources
        .problem
        .as_deref()
        .expect("a sentence");
    assert!(problem.contains("cancelled"), "{problem}");
    assert!(problem.contains("installed again"), "{problem}");
    assert!(!problem.contains("keeps working"), "{problem}");
    assert!(
        builds::installed(&data, &build).is_some_and(|installed| installed.damaged),
        "the damaged larp stays as it was"
    );
}

/// F5: the end of the link's larp install asks the system check again, so the space and the
/// downloads it judges are those of the larp now installed.
#[test]
fn the_end_of_the_links_install_asks_the_system_check_again() {
    let (forge, _zip) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    direct.worker.check = CheckRun::Idle;
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    direct.pump("the larp installed", |screen| {
        screen
            .builds
            .cards
            .first()
            .is_some_and(|card| card.installed && card.offer.is_none())
    });
    let checks = Arc::clone(&direct.checks);
    assert!(
        direct.worker.check != CheckRun::Idle || checks.load(Ordering::SeqCst) >= 1,
        "the system check was not asked after the link's larp was installed"
    );
    direct.wait_worker("the check after the install", |worker| {
        worker.check == CheckRun::Idle && checks.load(Ordering::SeqCst) == 1
    });
    assert_eq!(
        checks.load(Ordering::SeqCst),
        1,
        "one check asked after the install"
    );
}

/// A clear owns the link's look: a running look ends without a trace, a press on the offer waits
/// with the clear's sentence, and the clear's end asks the repository anew.
#[test]
fn a_storage_clear_owns_the_link_look_until_it_ends() {
    let (forge, _zip) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    let looks = direct.worker.larp_source.looks;
    direct.worker.source_check_begun();
    assert!(direct.worker.larp_source.look.is_some(), "a look stands");
    direct.worker.open(Page::Settings(Section::Storage));
    direct
        .worker
        .event(Event::ClearStorage(StorageClear::ShaderCache));
    direct.worker.show();
    assert!(
        direct.worker.larp_source.look.is_none(),
        "the clear ended the look without a trace"
    );
    assert!(
        direct.worker.larp_source.look_wanted,
        "the clear's end asks the repository anew"
    );
    assert!(
        direct.worker.builds_unavailable().is_some(),
        "a clear holds the builds"
    );
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    direct.worker.source_check_begun();
    direct.worker.show();
    let waiting = direct.worker.screen.clone();
    let waits = "Builds wait while files are cleared.";
    assert_eq!(waiting.more.sources.problem.as_deref(), Some(waits));
    assert_eq!(
        waiting
            .more
            .updates
            .offers
            .first()
            .and_then(|offer| offer.problem.as_deref()),
        Some(waits)
    );
    assert!(
        direct.worker.larp_source.look.is_none(),
        "no look runs during the clear"
    );
    assert!(!waiting.builds.busy, "the press started no install");
    let data = direct.data();
    let build = builds::larp_build(LINK).expect("the link's build");
    assert!(builds::installed(&data, &build).is_none());

    let after = direct.pump("the clear's end", |screen| {
        screen.storage.clearing.is_none()
    });
    assert_eq!(after.more.sources.problem, None);
    assert!(
        direct.worker.larp_source.looks > looks,
        "the clear's end asked the repository anew"
    );
}

/// A look or work end for another link or another data folder leaves this link's offer alone.
#[test]
fn a_look_or_work_end_for_another_link_or_folder_changes_nothing_here() {
    let (forge, _zip) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    let data = direct.data();
    let elsewhere = data.join("elsewhere");
    direct
        .worker
        .source_installed(LINK, Some(elsewhere.as_path()));
    direct
        .worker
        .source_after_removal(LINK, Some(elsewhere.as_path()));
    direct
        .worker
        .source_install_ended(LINK, Some(elsewhere.as_path()));
    direct.worker.source_installed(OTHER, Some(data.as_path()));
    direct
        .worker
        .source_after_removal(OTHER, Some(data.as_path()));
    direct.worker.show();
    assert!(
        direct.worker.larp_source.offer.is_some(),
        "the offer lives on"
    );
    assert_eq!(direct.worker.screen.more.sources.line, "Not downloaded yet");
    assert!(
        direct
            .worker
            .screen
            .more
            .updates
            .offers
            .iter()
            .any(|offer| offer.version == "v1.3.1")
    );
    direct.worker.source_installed(LINK, Some(data.as_path()));
    direct.worker.show();
    assert!(
        direct.worker.larp_source.offer.is_none(),
        "the same link and folder clears the offer"
    );
}

/// A press on another link's offer waits while a download runs and never cancels it.
#[test]
fn a_press_on_another_links_offer_waits_and_never_cancels_a_download() {
    // The first download is held 1.2 s by the stand-in so the second link's look answers while it
    // is still under way.
    let forge = Forge::start();
    let zip = ascii_zip();
    let body = String::from_utf8(zip.clone()).expect("the zip is ASCII");
    let assets = larp_assets_of(&forge, &zip, 7, DATE);
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of("v1.3.1", DATE, &assets)]).to_string()),
    );
    let other_assets = larp_assets_of(&forge, &zip, 9, DATE_LATER);
    forge.put(
        &larp_releases_path(OTHER),
        Answer::Body(json!([release_of("v1.3.2", DATE_LATER, &other_assets)]).to_string()),
    );
    forge.put(
        "/files/larp-v1.3.1-linux-linux-FULL.zip",
        Answer::Late(Duration::from_millis(1200), body),
    );
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("link A's offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    direct.worker.event(Event::UseLarpSource(OTHER.to_owned()));
    let switched = direct.pump("link B's offer", |screen| {
        screen.more.sources.repository.as_deref() == Some(OTHER)
            && screen
                .more
                .updates
                .offers
                .first()
                .is_some_and(|offer| offer.version == "v1.3.2")
    });
    assert!(
        switched.builds.busy || switched.builds.hidden_work.is_some(),
        "A's work is still under way"
    );
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.2".to_owned()));
    direct.worker.show();
    let refused = direct.worker.screen.clone();
    let busy = "Another build is being installed or removed. Try again once it's done.";
    assert_eq!(
        refused
            .more
            .updates
            .offers
            .first()
            .and_then(|offer| offer.problem.as_deref()),
        Some(busy)
    );
    direct.pump("A's install finished", |screen| {
        !screen.builds.busy && screen.builds.hidden_work.is_none()
    });
    let data = direct.data();
    let a = builds::larp_build(LINK).expect("A's build");
    assert!(
        builds::installed(&data, &a).is_some(),
        "A's download was cancelled"
    );
    let b = builds::larp_build(OTHER).expect("B's build");
    assert!(
        builds::installed(&data, &b).is_none(),
        "B started an install while A was under way"
    );
    let after = direct.worker.screen.clone();
    assert!(
        after
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.2"),
        "B's offer still stands"
    );
    assert_eq!(
        after
            .more
            .updates
            .offers
            .first()
            .and_then(|offer| offer.problem.as_deref()),
        None,
        "the refusal went with the work that caused it"
    );
    // Removing A's leftover while B is in use leaves B's look alone.
    let leftover = direct.pump("A's leftover card", |screen| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.source == BuildSource::Unlisted)
    });
    let index = leftover
        .builds
        .cards
        .iter()
        .position(|card| card.source == BuildSource::Unlisted)
        .expect("the leftover card");
    let id = match &leftover.builds.cards[index].id {
        BuildRef::Id(id) => id.clone(),
        BuildRef::Official => panic!("a leftover card with the official id"),
    };
    let consent = leftover.builds.consents[index].clone();
    direct.worker.source_check_begun();
    let looks = direct.worker.larp_source.looks;
    assert!(direct.worker.larp_source.look.is_some(), "B's look stands");
    direct
        .worker
        .event(Event::RemoveBuild(BuildRef::Id(id), consent));
    direct.worker.show();
    assert!(
        direct.worker.larp_source.look.is_some(),
        "removing A's leftover ended B's look"
    );
    assert_eq!(
        direct.worker.larp_source.looks, looks,
        "removing A's leftover asked B's repository again"
    );
    direct.pump("A's leftover removed", |screen| {
        !screen.builds.busy
            && screen
                .builds
                .cards
                .iter()
                .all(|card| card.source != BuildSource::Unlisted)
    });
    assert!(builds::installed(&data, &a).is_none());
}

/// A look answer counts only while its look still runs: an answer for a look already answered,
/// and one whose look an install ended, change nothing.
#[test]
fn a_look_answer_is_taken_only_while_its_look_runs() {
    let (forge, _zip) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    let number = direct.worker.larp_source.looks;
    let data = direct.data();
    let mut newer = direct
        .worker
        .larp_source
        .offer
        .as_ref()
        .expect("the offer")
        .2
        .clone();
    newer.to = "v9.9.9".to_owned();
    direct.worker.source_looked(
        number,
        LINK.to_owned(),
        data.clone(),
        Ok(Some(newer.clone())),
    );
    direct.worker.show();
    assert_eq!(
        direct
            .worker
            .larp_source
            .offer
            .as_ref()
            .map(|(_, _, update)| update.to.as_str()),
        Some("v1.3.1"),
        "an answer for a finished look was taken"
    );
    direct.worker.source_installed(LINK, Some(data.as_path()));
    direct
        .worker
        .source_looked(number, LINK.to_owned(), data, Ok(Some(newer)));
    direct.worker.show();
    assert!(
        direct.worker.larp_source.offer.is_none(),
        "an answer whose look the install ended was taken"
    );
}

/// A failed look shows on the link's card as well as on Sources, and Check for updates asks the
/// repository again.
#[test]
fn a_failed_look_shows_on_the_link_card_and_a_check_asks_again() {
    let forge = Forge::start();
    forge.put(&larp_releases_path(LINK), Answer::Status(404));
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    let failed = direct.pump("the failed look", |screen| {
        screen.more.sources.problem.is_some()
    });
    assert_eq!(
        failed.builds.cards[0].problem, failed.more.sources.problem,
        "the link's card does not say why the look failed"
    );
    let zip = larp_zip(b"the fork");
    let assets = larp_assets(&forge, &zip);
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of("v1.3.1", DATE, &assets)]).to_string()),
    );
    direct.worker.event(Event::CheckBuilds);
    let offered = direct.pump("the offer after the check", |screen| {
        screen.more.sources.problem.is_none()
            && screen
                .more
                .updates
                .offers
                .first()
                .is_some_and(|offer| offer.version == "v1.3.1")
    });
    assert_eq!(offered.builds.cards[0].problem, None);
}

/// A game owns the look while it runs: the look ends without a trace and the game's end asks
/// the repository anew.
#[test]
fn a_game_owns_the_look_and_its_end_asks_again() {
    let (forge, _zip) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    let looks = direct.worker.larp_source.looks;
    direct.worker.source_check_begun();
    assert!(direct.worker.larp_source.look.is_some(), "a look stands");
    direct.worker.external_game = Some(direct.data());
    direct.worker.show();
    assert!(
        direct.worker.larp_source.look.is_none(),
        "the game did not end the look"
    );
    assert!(direct.worker.larp_source.look_wanted);
    direct.worker.source_check_begun();
    direct.worker.show();
    assert!(
        direct.worker.larp_source.look.is_none(),
        "a look started during the game"
    );
    direct.worker.external_game = None;
    direct.worker.show();
    assert_eq!(
        direct.worker.larp_source.looks,
        looks + 2,
        "the game's end did not ask the repository anew"
    );
    assert!(direct.worker.larp_source.look.is_some());
}

/// A data folder that fails its judgement says why beside the link's card, under the key the
/// card and the Sources row read.
#[test]
fn a_refused_data_folder_shows_beside_the_link_card() {
    let (forge, _zip) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    let offered = direct.pump("the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    let consent = offered.builds.consents[0].clone();
    direct.worker.screen.folder = Slot::Empty;
    direct
        .worker
        .event(Event::InstallBuild(BuildRef::Official, consent, false));
    direct.worker.show();
    let card = &direct.worker.screen.builds.cards[0];
    assert!(
        card.problem.is_some(),
        "the refusal is not beside the link's card: {card:?}"
    );
    assert_eq!(
        card.problem.as_deref(),
        direct.worker.screen.more.sources.problem.as_deref()
    );
    assert!(!direct.worker.screen.builds.busy, "no work started");
}

/// Stored addresses, hosts and a link that no rule accepts are not shown as the person's and do
/// not light Back to recommended.
#[test]
fn stored_unusable_sources_are_not_shown_or_counted() {
    let mut direct = Direct::start();
    let mut value = serde_json::to_value(&direct.worker.more).expect("the settings");
    value["sources"]["proton"] = json!(["http://mirror.example/plain.tar.gz"]);
    value["sources"]["hosts"] = json!(["https://hosts.example"]);
    value["sources"]["larp_repository"] = json!("https://forge.example/only-owner");
    direct.worker.more = serde_json::from_value(value).expect("the stored settings");
    direct.worker.show();
    let shown = direct.worker.screen.clone();
    assert!(
        !shown.more.sources.changed,
        "unusable entries count as no change"
    );
    assert_eq!(shown.more.sources.repository, None);
    assert!(
        shown
            .more
            .sources
            .rows
            .iter()
            .all(|row| row.added.is_empty())
    );
}

#[test]
fn an_unconfirmed_link_waits_for_the_warning_and_a_newer_release_for_its_click() {
    let (forge, _) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    // A settings file that names the link without the warning's yes, as another launcher wrote.
    direct
        .worker
        .more
        .sources
        .set_larp_repository(LINK)
        .expect("the link stored");
    let shown = direct.pump("the unconfirmed link", |screen| {
        screen.more.sources.repository.as_deref() == Some(LINK)
    });
    assert_eq!(shown.more.sources.line, "Not confirmed yet");
    assert_eq!(shown.more.sources.problem, None);
    assert!(
        shown
            .more
            .updates
            .offers
            .iter()
            .all(|offer| offer.what != Offered::Larp)
    );
    let card = &shown.builds.cards[0];
    assert_eq!(card.source, BuildSource::Link);
    assert!(card.ask_first);
    assert!(card.offer.is_none());
    assert!(
        direct.worker.larp_source.look.is_none() && !direct.worker.larp_source.look_wanted,
        "no host is asked before the warning's yes"
    );

    // An install that gets here without the warning's yes does nothing.
    let consent = shown.builds.consents[0].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Official,
        consent.clone(),
        false,
    ));
    direct.worker.show();
    assert!(direct.settings().confirmed_larp.is_none());
    assert!(!direct.worker.screen.builds.cards[0].installed);

    // With the warning answered, the link is confirmed, looked at, and the download starts once
    // the repository offers its release.
    direct
        .worker
        .event(Event::InstallBuild(BuildRef::Official, consent, true));
    let installed = direct.pump("the confirmed link's download", |screen| {
        screen
            .builds
            .cards
            .first()
            .is_some_and(|card| card.installed && card.offer.is_none())
            && screen.more.sources.line == "v1.3.1 installed"
    });
    assert!(installed.more.sources.changed);
    let on_disk = direct.settings();
    let build = builds::larp_build(LINK).expect("the link's build");
    assert!(builds::larp_confirmed(&on_disk, &build));
    direct
        .worker
        .start_files(&direct.updates, &direct.worker.more, &direct.data())
        .expect("the confirmed link's larp is the start");
}

#[test]
fn a_newer_release_or_a_changed_file_waits_for_its_own_click() {
    let (forge, zip) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    let first = direct.pump("the first offer", |screen| {
        screen.more.sources.line == "Not downloaded yet"
            && screen
                .more
                .updates
                .offers
                .first()
                .is_some_and(|offer| offer.version == "v1.3.1")
    });
    assert_eq!(
        first.builds.cards[0].offer,
        Some(BuildOffer {
            version: "v1.3.1".to_owned(),
            size: zip.len() as u64,
            repair: false,
            changed: false,
        })
    );
    // Install the first release so a newer one can be offered against it.
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    direct.pump("the first install", |screen| {
        screen
            .builds
            .cards
            .first()
            .is_some_and(|card| card.installed && card.offer.is_none())
    });
    // A newer release is an offer, not a silent replacement.
    let assets = larp_assets(&forge, &zip);
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of("v1.3.2", DATE_LATER, &assets)]).to_string()),
    );
    direct.worker.source_check_begun();
    let newer = direct.pump("the newer offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.sentence.starts_with("A new version of larp"))
    });
    let offer = newer.more.updates.offers.first().expect("the newer offer");
    assert_eq!(offer.version, "v1.3.2");
    assert_eq!(
        offer.sentence,
        "A new version of larp from forge.example/maker/larp is available (v1.3.2)! Install update?"
    );
    assert_eq!(
        offer.notes,
        "The larp you have keeps working until the new one is installed."
    );
    assert_eq!(
        newer.builds.cards[0].offer,
        Some(BuildOffer {
            version: "v1.3.2".to_owned(),
            size: zip.len() as u64,
            repair: false,
            changed: false,
        })
    );
    // The old larp keeps starting until the person takes it.
    let data = direct.data();
    assert_eq!(
        builds::larp_in_use(&direct.worker.more, &data).map(|(_, installed)| installed.version),
        Some("v1.3.1".to_owned())
    );
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.2".to_owned()));
    direct.pump("the newer install", |screen| {
        screen.more.sources.line == "v1.3.2 installed"
            && screen
                .builds
                .cards
                .first()
                .is_some_and(|card| card.installed && card.offer.is_none())
    });

    // The same tag with other bytes is also an offer of its own.
    let other_zip = larp_zip(b"other bytes");
    let other_assets = larp_assets_of(&forge, &other_zip, 9, DATE_LATEST);
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of("v1.3.2", DATE_LATER, &other_assets)]).to_string()),
    );
    direct.worker.source_check_begun();
    let changed = direct.pump("the changed-file offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.sentence.starts_with("The larp file for v1.3.2"))
    });
    assert_eq!(
        changed.more.updates.offers[0].sentence,
        "The larp file for v1.3.2 from forge.example/maker/larp changed! Get the new copy?"
    );
    assert_eq!(
        changed.more.updates.offers[0].notes,
        "The larp you have keeps working until you install the changed file."
    );
    // The card knows the whole larp is not damaged: this is an update to the changed file.
    assert_eq!(
        changed.builds.cards[0].offer,
        Some(BuildOffer {
            version: "v1.3.2".to_owned(),
            size: other_zip.len() as u64,
            repair: false,
            changed: true,
        })
    );
    // While the game runs, Check now asks nothing and the look waits for its end.
    direct.worker.external_game = Some(data);
    let newer_assets = larp_assets_of(&forge, &zip, 11, DATE_LATEST);
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of("v1.3.3", DATE_LATEST, &newer_assets)]).to_string()),
    );
    direct.worker.source_check_begun();
    direct.worker.show();
    assert!(
        direct.worker.larp_source.look_wanted,
        "the look waits for the game's end"
    );
    assert!(
        !direct
            .worker
            .larp_source
            .look
            .as_ref()
            .is_some_and(|look| matches!(look.state, LookState::Running(_))),
        "no look starts while a game runs"
    );
    direct.worker.external_game = None;
    let waited = direct.pump("the look after the game", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.3")
    });
    assert!(waited.more.sources.problem.is_none());
}

#[test]
fn an_answer_for_an_old_link_or_folder_changes_nothing() {
    let (forge, _zip) = forge_with("v1.3.1", b"the fork");
    let other_zip = larp_zip(b"the other fork");
    let other_assets = larp_assets(&forge, &other_zip);
    forge.put(
        &larp_releases_path(OTHER),
        Answer::Body(json!([release_of("v1.3.2", DATE_LATER, &other_assets)]).to_string()),
    );
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the first link's offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.1")
    });
    let old_number = direct.worker.larp_source.looks;
    let stale = direct
        .worker
        .larp_source
        .offer
        .as_ref()
        .expect("the old offer")
        .2
        .clone();
    let data = direct.data();
    // The person switches to another link while nothing more is known of it yet.
    direct.worker.event(Event::UseLarpSource(OTHER.to_owned()));
    direct.worker.show();
    assert_eq!(
        direct.worker.screen.more.sources.repository.as_deref(),
        Some(OTHER)
    );
    // An answer for the old link, and one for the wrong folder, change nothing.
    direct.worker.source_looked(
        old_number,
        LINK.to_owned(),
        data.clone(),
        Ok(Some(stale.clone())),
    );
    direct.worker.source_looked(
        old_number + 1,
        OTHER.to_owned(),
        data.join("elsewhere"),
        Ok(Some(stale)),
    );
    direct.worker.show();
    assert_eq!(
        direct.worker.screen.more.sources.repository.as_deref(),
        Some(OTHER)
    );
    assert_eq!(direct.worker.screen.more.updates.offers.len(), 0);
    // The new link's own answer is taken.
    let shown = direct.pump("the other link's offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.version == "v1.3.2")
    });
    assert_eq!(shown.more.sources.repository.as_deref(), Some(OTHER));
    assert_eq!(
        shown.more.updates.offers[0].sentence,
        "larp from forge.example/maker/other is available (v1.3.2)!"
    );
}

#[test]
fn addresses_hosts_and_back_to_recommended_save_and_clear_the_link() {
    let (forge, _) = forge_with("v1.3.1", b"the fork");
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the link saved", |screen| {
        screen.more.sources.repository.as_deref() == Some(LINK)
    });
    direct.worker.event(Event::AddSourceAddress(
        SourcePart::Proton,
        "https://mirror.example/extra.tar.gz".to_owned(),
    ));
    let added = direct.pump("the address added", |screen| {
        screen.more.sources.rows.iter().any(|row| {
            row.kind == SourceKind::Proton && row.added == ["https://mirror.example/extra.tar.gz"]
        })
    });
    assert!(added.more.sources.changed);
    assert_eq!(
        direct.settings().sources.addresses(SourcePart::Proton),
        ["https://mirror.example/extra.tar.gz"]
    );
    // An invalid address is refused by the worker too: nothing changes.
    direct.worker.event(Event::AddSourceAddress(
        SourcePart::Proton,
        "http://mirror.example/plain.tar.gz".to_owned(),
    ));
    direct.worker.show();
    assert_eq!(
        direct.settings().sources.addresses(SourcePart::Proton),
        ["https://mirror.example/extra.tar.gz"]
    );
    direct.worker.event(Event::AddSourceHost(
        "https://hosts.example/list/".to_owned(),
    ));
    direct.pump("the host added", |screen| {
        screen.more.sources.rows.iter().any(|row| {
            row.kind == SourceKind::Hosts && row.added == ["https://hosts.example/list/"]
        })
    });
    assert_eq!(
        direct.settings().sources.hosts(),
        ["https://hosts.example/list/"]
    );
    direct.worker.event(Event::RemoveSourceAddress(
        SourcePart::Proton,
        "https://mirror.example/extra.tar.gz".to_owned(),
    ));
    direct.pump("the address removed", |screen| {
        screen
            .more
            .sources
            .rows
            .iter()
            .all(|row| row.kind != SourceKind::Proton || row.added.is_empty())
    });
    direct.worker.event(Event::RemoveSourceHost(
        "https://hosts.example/list/".to_owned(),
    ));
    direct.pump("the host removed", |screen| {
        screen
            .more
            .sources
            .rows
            .iter()
            .all(|row| row.added.is_empty())
    });
    // Back to recommended clears the link, the warning's yes, the addresses and the hosts.
    direct.worker.event(Event::Recommended(Section::Sources));
    let cleared = direct.pump("the recommended sources", |screen| {
        screen.more.sources.repository.is_none() && !screen.more.sources.changed
    });
    assert_eq!(cleared.builds.cards[0].source, BuildSource::Official);
    assert!(cleared.more.updates.larp_source.is_none());
    assert_eq!(cleared.more.updates.offers.len(), 0);
    let on_disk = direct.settings();
    assert!(on_disk.sources.is_recommended());
    assert!(on_disk.confirmed_larp.is_none());
    let files = direct
        .worker
        .start_files(&direct.updates, &direct.worker.more, &direct.data())
        .expect("the official larp's files are the start again");
    assert!(files.build.is_none());
    assert!(!matches!(direct.worker.screen.stage, Stage::Failed(_)));
}

/// F3: the Updates status never says all is up to date while the link offers a release or its
/// download runs; when only the signed list is current, the usual all-up-to-date line stays.
#[test]
fn the_updates_status_never_says_all_is_up_to_date_while_the_link_offers_or_downloads() {
    // Only the signed list is current: the usual sentence.
    let mut signed = Direct::start();
    signed
        .worker
        .update_told(UpdateEvent::Checked(Checked::UpToDate {
            at: crate::ui::launcher::test_day(),
        }));
    let plain = signed.pump("the signed list current", |screen| {
        screen.more.updates.news.as_deref() == Some("You're all up to date. Last checked just now.")
    });
    assert_eq!(
        plain.more.updates.news.as_deref(),
        Some("You're all up to date. Last checked just now.")
    );

    let forge = Forge::start();
    let zip = ascii_zip();
    let body = String::from_utf8(zip.clone()).expect("the zip is ASCII");
    let assets = larp_assets_of(&forge, &zip, 7, DATE);
    forge.put(
        &larp_releases_path(LINK),
        Answer::Body(json!([release_of("v1.3.1", DATE, &assets)]).to_string()),
    );
    let mut direct = Direct::start();
    direct.worker.source_door = Some(door(&forge));
    direct.worker.event(Event::UseLarpSource(LINK.to_owned()));
    direct.pump("the link's offer", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.source_larp)
    });
    direct
        .worker
        .update_told(UpdateEvent::Checked(Checked::UpToDate {
            at: crate::ui::launcher::test_day(),
        }));
    let offered = direct.pump("the status above the offer", |screen| {
        screen
            .more
            .updates
            .offers
            .iter()
            .any(|offer| offer.source_larp)
            && screen.more.updates.news.is_some()
    });
    assert_eq!(
        offered.more.updates.news.as_deref(),
        Some("Last checked just now."),
        "all up to date above an offer"
    );

    // While the download runs, the status stays the same.
    forge.put(
        "/files/larp-v1.3.1-linux-linux-FULL.zip",
        Answer::Late(Duration::from_millis(800), body),
    );
    direct
        .worker
        .event(Event::TakeOffer(Offered::Larp, "v1.3.1".to_owned()));
    let downloading = direct.pump("the link's download under way", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.source_larp && offer.cancels)
    });
    assert_eq!(
        downloading.more.updates.news.as_deref(),
        Some("Last checked just now."),
        "all up to date while the download runs"
    );
    direct.worker.cancel_build();
    direct.pump("the cancelled download", |screen| {
        screen
            .more
            .updates
            .offers
            .first()
            .is_some_and(|offer| offer.problem.is_some())
    });
}
