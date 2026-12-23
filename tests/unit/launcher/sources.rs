//! The larp's source in the launcher's thread: its look and its offer, its confirmation before a
//! download, an answer for an old link, Check now, and the download addresses and hosts.

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use super::{LookState, SourceDoor};
use crate::engine::builds::tests::{Answer, Forge};
use crate::engine::builds::{self, LookupError};
use crate::engine::fetch;
use crate::engine::find;
use crate::engine::hardware::{Needs, Report, Sandbox};
use crate::engine::launch;
use crate::engine::list::{Build, Lists};
use crate::engine::setup::{self, Files, Host, Ready, SetupError};
use crate::engine::state::{DataFolder, Folders, Settings, SourcePart};
use crate::engine::update::Updates;
use crate::ui::launcher::{CheckRun, Message, Parts, Worker};
use crate::ui::portal::Portal;
use crate::ui::screen::{
    BuildRef, BuildSource, Event, Offered, Screen, Section, SourceKind, Stage,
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
            check: Arc::new(|_: &Needs| Report {
                cards: Vec::new(),
                card: None,
                wayland: None,
                memory: None,
                threads: None,
                display: None,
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
        let end = Instant::now() + WAIT;
        loop {
            self.worker.show();
            if wanted(&self.worker.screen) {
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
    assert_eq!(
        builds::larp_in_use(&direct.worker.more, &data).map(|(_, installed)| installed.version),
        Some("v1.3.1".to_owned())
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
    direct.pump("the first offer", |screen| {
        screen.more.sources.line == "Not downloaded yet"
            && screen
                .more
                .updates
                .offers
                .first()
                .is_some_and(|offer| offer.version == "v1.3.1")
    });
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
    direct
        .worker
        .event(Event::RemoveSourceAddress(SourcePart::Proton, 0));
    direct.pump("the address removed", |screen| {
        screen
            .more
            .sources
            .rows
            .iter()
            .all(|row| row.kind != SourceKind::Proton || row.added.is_empty())
    });
    direct.worker.event(Event::RemoveSourceHost(0));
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
