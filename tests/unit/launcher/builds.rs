//! The builds on Play's cards, in the build sheet and on the Builds page, driven through the
//! launcher's thread: a list of invented builds, a stand-in for the makers' repositories, and the
//! real install from a local server.

use std::collections::BTreeSet;
use std::fs;
use std::io::{Cursor, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use crate::engine::builds::tests::{Answer as Response, Forge, release};
use crate::engine::builds::{self as engine_builds, InstallError, LookupError, Release};
use crate::engine::fetch::{self, Archive, Progress as Fetched, Step};
use crate::engine::find;
use crate::engine::hardware::{
    Card, Driver, DriverId, Kind as CardKind, Maker, Needs, Report, Sandbox, SystemFacts,
};
use crate::engine::launch;
use crate::engine::list::{Accepted, Build, Lists};
use crate::engine::mods::Tools;
use crate::engine::setup::{self, Files, Host, Part, Planned, Ready, SetupError};
use crate::engine::state::{DataFolder, Folders, Settings};
use crate::engine::test_server::Server;
use crate::engine::update::Updates;
use crate::engine::update::tests::Key;
use crate::ui::launcher::{InstallBuild, Launcher, LookUp, Message, Parts, Worker};
use crate::ui::portal::Portal;
use crate::ui::screen::{
    BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Event, Page, Progress, Screen, Stage,
    Step as Shown,
};
use crate::ui::words;

const WAIT: Duration = Duration::from_secs(20);
/// How a repository refuses a build's release.
type Refusal = fn(&Build) -> LookupError;
const BUILT_IN: &str = include_str!("../../../src/engine/list/built-in.json");
/// larp's release that the built-in list names for an AMD, NVIDIA or Intel card on Linux.
const OFFICIAL: &str = "v1.3.1";
const FAST: &str = "0270732ba77ca4a202e5daac5bd19ea4ae7449cf14b1b4b311094939890f0e8d";

fn folder(id: &str) -> String {
    let source = match id {
        "fast" => FAST,
        "wide" => "4479dcd9595111890f7bca727eeff0d8ae8f05285f1c6959b6f21bd675ea18a0",
        "other" => "f0eef928af04ad145d1b8c4380ce379e3a5ddcbbb60b3ef3a2818eb2cc31cf90",
        "pad" => "18b8e4bcf16221634075574391fc36e5e2ea49f37ed6b0fb1943dce27ba1fcea",
        "plain" => "8d8b8a87a3cd02b2c79f0de045febed2a8de7dc85d0bfd6b6de128547870cdd5",
        "fast-moved" => "bfa8dca2ae96505eefe5cab1db340931e0e6df744ecf2605dde81811093276bd",
        "wide-moved" => "226791d1961feed10922642262ad25cd6aaea68aa8236ecd8d8aad68175f82b8",
        "other-exe" => "47d4efb470c349cbe0960bc38db91b11364f458a466562a28a713f62e0b48d4e",
        _ => panic!("unknown source {id}"),
    };
    format!("tools/maker-{source}")
}

/// The folders of one test, with the game's two paths kept in the settings.
struct Fixture {
    root: tempfile::TempDir,
    folders: Folders,
}

impl Fixture {
    fn new() -> Self {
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
        Self { root, folders }
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.folders.config).settings
    }

    fn warned(&self) -> BTreeSet<String> {
        self.settings().warned_sources.into_keys().collect()
    }

    fn data(&self) -> &Path {
        &self.folders.data
    }

    /// What the stand-in for the setup was given, when it was called.
    fn prepared(&self) -> Option<String> {
        fs::read_to_string(self.root.path().join("prepared")).ok()
    }
}

/// A build of the test's own, offered on Linux to the card makers `makers` and to every other but
/// `not_makers`.
fn entry(id: &str, name: &str, makers: &[&str], not_makers: &[&str]) -> Value {
    json!({
        "id": id,
        "name": name,
        "line": format!("{name}, a build of the test's own."),
        "repository": format!("https://forge.example/maker/{id}"),
        "executable": "bin/run.exe",
        "systems": ["linux"],
        "makers": makers,
        "not_makers": not_makers,
    })
}

/// The update thread over the built-in list with `builds` in it, asking no host.
fn updates(config: &Path, builds: &[Value]) -> Arc<Updates> {
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["builds"] = Value::Array(builds.to_vec());
    let key = Lists::open(config).trusted_key().to_owned();
    let lists = Lists::open_from(config, &key, &list.to_string()).expect("the list with builds");
    Arc::new(Updates::start(lists, config, None, false, |_| {}).expect("the update thread"))
}

/// The update thread over the built-in list with `builds` and `soon` in it, asking no host.
fn updates_with_soon(config: &Path, builds: &[Value], soon: &[Value]) -> Arc<Updates> {
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["builds"] = Value::Array(builds.to_vec());
    list["soon"] = Value::Array(soon.to_vec());
    let key = Lists::open(config).trusted_key().to_owned();
    let lists = Lists::open_from(config, &key, &list.to_string()).expect("the list with builds");
    Arc::new(Updates::start(lists, config, None, false, |_| {}).expect("the update thread"))
}

fn card(maker: Maker) -> Card {
    Card {
        name: "A graphics card".to_owned(),
        maker,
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

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, content) in entries {
        let options = SimpleFileOptions::default().unix_permissions(0o644);
        archive.start_file(name, options).expect("pack a file");
        archive.write_all(content).expect("write a file");
    }
    archive.finish().expect("end the archive").into_inner()
}

/// A release of the build "Fast", served from its own local server.
struct Served {
    release: Release,
    server: Server,
}

fn served(version: &str, published: u64) -> Served {
    let run = format!("run {version}");
    served_of(
        version,
        published,
        &[
            ("bin/run.exe", run.as_bytes()),
            ("bin/shader-replace/a.dxil", b"shader".as_slice()),
        ],
    )
}

/// A release of a build with the files `entries` names, served from its own local server.
fn served_of(version: &str, published: u64, entries: &[(&str, &[u8])]) -> Served {
    let archive = zip_of(entries);
    let server = Server::of(&archive);
    let asset = format!("build-{version}.zip");
    let release = Release {
        version: version.to_owned(),
        published,
        fraction: String::new(),
        asset: asset.clone(),
        size: archive.len() as u64,
        source: FAST.parse().expect("Fast's source key"),
        download: fetch::Download::Single(server.address(&asset)),
        sums: None,
        archive: Archive::Zip,
    };
    Served { release, server }
}

/// A look-up that finds `release` and counts the asks.
fn finding(release: &Release, asked: &Arc<AtomicUsize>) -> Arc<LookUp> {
    let (release, asked) = (release.clone(), Arc::clone(asked));
    Arc::new(move |build: &Build, _: &fetch::Cancel| {
        asked.fetch_add(1, Ordering::SeqCst);
        Ok(Release {
            source: engine_builds::Source::of(build).key(),
            ..release.clone()
        })
    })
}

/// The real install of a release, from the server of its version.
fn installing(servers: &[&Served]) -> Arc<InstallBuild> {
    let doors: Vec<(String, SocketAddr)> = servers
        .iter()
        .map(|served| (served.release.version.clone(), served.server.door))
        .collect();
    Arc::new(
        move |data: &DataFolder,
              build: &Build,
              release: &Release,
              cancel: &fetch::Cancel,
              progress: &mut dyn FnMut(Fetched)| {
            let (_, door) = doors
                .iter()
                .find(|(version, _)| *version == release.version)
                .expect("a server for the release");
            engine_builds::install_with(
                &fetch::Conduct::through(*door),
                data.path(),
                build,
                release,
                cancel,
                progress,
            )
        },
    )
}

/// The stand-in for the setup: notes the build it was given in place of larp, plans that build's
/// step, and goes no further.
fn noting_the_build(
    _: &DataFolder,
    files: &Files,
    host: &Host,
    _: &fetch::Cancel,
    report: &mut dyn FnMut(setup::Event),
) -> Result<Ready, SetupError> {
    let build = files
        .build
        .as_ref()
        .map(|build| format!("{} {}", build.id, build.version));
    fs::write(host.person_home.join("prepared"), format!("{build:?}")).expect("note the build");
    if let Some(build) = &files.build {
        report(setup::Event::Plan(vec![Planned {
            part: Part::Build,
            version: build.version.clone(),
            is_here: true,
            download: 0,
            size: 0,
        }]));
    }
    Err(SetupError::Cancelled)
}

fn parts(
    fixture: &Fixture,
    maker: Option<Maker>,
    updates: Arc<Updates>,
    look_up: Arc<LookUp>,
    install_build: Arc<InstallBuild>,
) -> Parts {
    Parts {
        folders: Ok(fixture.folders.clone()),
        home: Some(fixture.root.path().to_owned()),
        portal: Portal::at("unix:path=/nonexistent/sixstar-test-bus".to_owned()),
        exe_from_folder: find::exe_from_folder,
        folder_from_exe: find::folder_from_exe,
        look: Arc::new(|_, _| None),
        check: Arc::new(move |_: &Needs| Report {
            cards: Vec::new(),
            card: maker.map(card),
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        }),
        trial: Arc::new(|| Sandbox::Works),
        log: Arc::new(|_: &str| {}),
        prepare: noting_the_build,
        reset: |_, _, _, _, _| Err(SetupError::Cancelled),
        winecfg: |_, _, _, _, _, _| Err(SetupError::Cancelled),
        start: |_, _, _| Err(launch::StartError::AlreadyRunning),
        updates: Some(updates),
        update_events: None,
        clock: crate::ui::launcher::test_day,
        download_folder: None,
        person: crate::ui::launcher::test_person(),
        look_up,
        install_build,
        ask_site: Arc::new(|| Some(200)),
        open_browser: Arc::new(|_| Ok(())),
    }
}

/// A launcher, and the screens it showed.
struct Run {
    launcher: Launcher,
    screens: mpsc::Receiver<Screen>,
    last: Option<Screen>,
}

impl Run {
    fn start(parts: Parts) -> Self {
        let (sender, screens) = mpsc::channel();
        let launcher = Launcher::start(parts, move |screen| {
            drop(sender.send(screen));
        })
        .expect("start the launcher");
        Self {
            launcher,
            screens,
            last: None,
        }
    }

    fn handle(&self, event: Event) {
        self.launcher.handle(event);
    }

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

    /// The screen once every event handed in before it is done: the launcher takes them in
    /// order, and going to another place and back shows a screen after them. Mods starts nothing
    /// of its own, where Saves reads the saves.
    fn settled(&mut self) -> Screen {
        self.handle(Event::OpenMods);
        self.until("the Mods page", |screen| screen.page == Page::Mods);
        self.handle(Event::Back);
        self.until("Play", |screen| screen.page == Page::Main)
    }

    /// The screen once the system check has answered for an NVIDIA card and Play can start:
    /// larp's official release for that card is known.
    fn ready(&mut self) -> Screen {
        self.until("ready to play", |screen| {
            screen.stage == Stage::Ready
                && screen.builds.cards.first()
                    == Some(&BuildCard::official(Some(OFFICIAL.to_owned()), false))
        })
    }

    /// The consent token the card of `id` last showed.
    fn consent(&mut self, id: &str) -> String {
        let screen = self.until(&format!("the card of {id}"), |screen| {
            screen
                .builds
                .cards
                .iter()
                .any(|card| matches!(&card.id, BuildRef::Id(known) if known == id))
        });
        consent_for(&screen, id)
    }
}

/// The consent token the card of `id` shows on `screen`.
fn consent_for(screen: &Screen, id: &str) -> String {
    let index = screen
        .builds
        .cards
        .iter()
        .position(|card| matches!(&card.id, BuildRef::Id(known) if known == id))
        .expect("the build's card");
    screen
        .builds
        .consents
        .get(index)
        .cloned()
        .expect("the consent its card showed")
}

/// A worker driven on the test's own thread, so that a test can change the signed list in use
/// between a card and the action that follows it.
struct Direct {
    worker: Worker,
    messages: mpsc::Receiver<Message>,
}

impl Direct {
    fn start(
        fixture: &Fixture,
        maker: Option<Maker>,
        updates: Arc<Updates>,
        look_up: Arc<LookUp>,
        install_build: Arc<InstallBuild>,
    ) -> Self {
        let (sender, messages) = mpsc::channel();
        let parts = parts(fixture, maker, updates, look_up, install_build);
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        let card = maker.map(card);
        worker.known_card.clone_from(&card);
        worker.report = Some(Report {
            cards: Vec::new(),
            card,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        // The system check is never asked here: a choice that asks for another leaves it idle.
        worker.check = crate::ui::launcher::CheckRun::Running;
        let mut direct = Self { worker, messages };
        direct.worker.look_at_builds();
        direct.pump("the first look at the builds", |screen| {
            screen
                .builds
                .cards
                .first()
                .is_some_and(|card| card.version.is_some())
        });
        direct
    }

    fn screen(&mut self) -> Screen {
        self.worker.show();
        self.worker.screen.clone()
    }

    /// Feeds the worker what its threads send until its screen passes `wanted`.
    fn pump(&mut self, what: &str, wanted: impl Fn(&Screen) -> bool) -> Screen {
        self.wait(what, |worker| wanted(&worker.screen))
    }

    /// Feeds the worker what its threads send until `done` holds for it.
    fn wait(&mut self, what: &str, done: impl Fn(&Worker) -> bool) -> Screen {
        let end = Instant::now() + WAIT;
        loop {
            self.worker.show();
            if done(&self.worker) {
                return self.worker.screen.clone();
            }
            let left = end.saturating_duration_since(Instant::now());
            let message = self.messages.recv_timeout(left).unwrap_or_else(|error| {
                panic!(
                    "{what}: no such screen ({error}); the last was {:?}",
                    self.worker.screen
                )
            });
            match message {
                Message::BuildsSeen(look, seen) => self.worker.builds_seen(look, seen),
                Message::LookedUp(check, id, repository, answer) => {
                    self.worker.looked_up(check, id, &repository, answer);
                }
                Message::BuildsChecked(check) => self.worker.builds_checked(check),
                Message::BuildWorked(number, worked) => self.worker.build_worked(number, worked),
                Message::Job(number, told) => self.worker.told(number, told),
                Message::ChangesChecked(number, key, opened) => {
                    self.worker.changes_checked(number, &key, opened);
                }
                Message::Event(event) => self.worker.event(event),
                Message::RequestOpened(site, opened) => self.worker.request_opened(site, opened),
                _ => panic!("{what}: a message this test does not feed"),
            }
            // The launcher's loop runs a click kept over a wait once its message is in.
            self.worker.go_on_with_play();
        }
    }

    /// The next look at the data folder, kept from the worker. The check of larp's settings files,
    /// which every screen may begin, answers in between.
    fn held_look(&mut self) -> (u64, super::Seen) {
        loop {
            match self.messages.recv_timeout(WAIT).expect("a look") {
                Message::BuildsSeen(look, seen) => return (look, seen),
                Message::ChangesChecked(number, key, opened) => {
                    self.worker.changes_checked(number, &key, opened);
                    self.worker.go_on_with_play();
                }
                _ => panic!("expected a look at the data folder"),
            }
        }
    }

    fn handle(&mut self, event: Event) {
        self.worker.event(event);
        self.worker.go_on_with_play();
    }

    /// Changes the signed list in use, as a check that accepted a newer one would.
    fn swap_list(&mut self, updates: Arc<Updates>) {
        self.worker.updates = Some(Arc::clone(&updates));
        self.worker.parts.updates = Some(updates);
    }
}

/// A build of the list on its card, as nothing is known of it yet but the list.
fn listed(id: &str, name: &str) -> BuildCard {
    BuildCard {
        id: BuildRef::Id(id.to_owned()),
        name: name.to_owned(),
        line: format!("{name}, a build of the test's own."),
        source: BuildSource::Maker,
        version: None,
        installed: false,
        offer: None,
        ask_first: true,
        work: None,
        problem: None,
        gray: false,
        reason: String::new(),
        sentence: String::new(),
    }
}

/// The card of "Fast" with `version` installed, its warning answered.
fn installed(version: &str) -> BuildCard {
    BuildCard {
        version: Some(version.to_owned()),
        installed: true,
        ask_first: false,
        ..listed("fast", "Fast")
    }
}

fn fast() -> Value {
    entry("fast", "Fast", &[], &[])
}

/// Installs Fast from `served` through the window, answering its warning, and gives the screen
/// that shows it installed.
fn install_fast(run: &mut Run, version: &str) -> Screen {
    let consent = run.consent("fast");
    run.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    run.until("Fast installed", |screen| {
        screen.builds.cards.get(1) == Some(&installed(version))
    })
}

/// The cards are larp's official release, then the builds the list offers this card's maker in
/// the list's order, then the ones kept for other systems or cards in the list's order, each gray
/// with its reason.
#[test]
fn the_cards_are_official_larp_then_the_builds_offered_for_the_cards_maker() {
    let builds = [
        entry("quick", "Quick", &[], &["amd"]),
        entry("quick-red", "Quick Red", &["amd"], &[]),
        entry("wide", "Wide", &[], &[]),
        json!({
            "id": "elsewhere",
            "name": "Elsewhere",
            "line": "Elsewhere, a build of the test's own.",
            "repository": "https://forge.example/maker/elsewhere",
            "executable": "run.exe",
            "systems": ["windows"],
        }),
    ];
    let official = || BuildCard::official(Some(OFFICIAL.to_owned()), false);
    let gray = |id: &str, name: &str, reason: &str| BuildCard {
        gray: true,
        reason: reason.to_owned(),
        ..listed(id, name)
    };
    let windows = "Made for Windows.";
    let amd = "Made for AMD cards.";
    let not_amd = "Not made for AMD cards.";
    let cases = [
        (
            Some(Maker::Amd),
            vec![
                official(),
                listed("quick-red", "Quick Red"),
                listed("wide", "Wide"),
                gray("quick", "Quick", not_amd),
                gray("elsewhere", "Elsewhere", windows),
            ],
        ),
        (
            Some(Maker::Nvidia),
            vec![
                official(),
                listed("quick", "Quick"),
                listed("wide", "Wide"),
                gray("quick-red", "Quick Red", amd),
                gray("elsewhere", "Elsewhere", windows),
            ],
        ),
        // No card named: the larp release every Linux card maker shares is picked, the builds for
        // every other maker show, and one kept for cards alone does not fit.
        (
            None,
            vec![
                official(),
                listed("quick", "Quick"),
                listed("wide", "Wide"),
                gray("quick-red", "Quick Red", amd),
                gray("elsewhere", "Elsewhere", windows),
            ],
        ),
    ];
    for (maker, expected) in cases {
        let fixture = Fixture::new();
        let updates = updates(&fixture.folders.config, &builds);
        let mut run = Run::start(parts(
            &fixture,
            maker,
            updates,
            finding(&served("v1", 100).release, &Arc::default()),
            installing(&[]),
        ));
        let screen = run.until(&format!("the cards for {maker:?}"), |screen| {
            screen.builds.cards == expected
        });
        assert_eq!(
            screen.builds.chosen, 0,
            "{maker:?}: official larp is chosen"
        );
        assert!(!screen.builds.sheet, "{maker:?}");
        // The sheet lists the same cards.
        run.handle(Event::OpenBuildSheet);
        let sheet = run.until("the sheet", |screen| screen.builds.sheet);
        assert_eq!(sheet.builds.cards, expected, "{maker:?}");
        run.handle(Event::CloseBuildSheet);
        run.until("the sheet closed", |screen| !screen.builds.sheet);
        // MANAGE BUILDS opens the Builds page, and the sheet goes with it.
        run.handle(Event::OpenBuildSheet);
        run.until("the sheet", |screen| screen.builds.sheet);
        run.handle(Event::OpenBuilds);
        let page = run.until("the Builds page", |screen| screen.page == Page::Builds);
        assert!(!page.builds.sheet, "{maker:?}");
    }
}

/// A build is installed only after its warning was answered, once; then it can be
/// chosen, the settings keep the choice, and it comes back after a restart. A build not
/// installed cannot be chosen.
#[test]
fn a_build_is_installed_after_its_warning_and_the_choice_of_it_is_kept() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let start = || {
        Run::start(parts(
            &fixture,
            Some(Maker::Nvidia),
            updates(&fixture.folders.config, &[fast()]),
            finding(&v1.release, &asked),
            installing(&[&v1]),
        ))
    };
    let mut run = start();
    run.until("Fast offered", |screen| {
        screen.builds.cards.get(1) == Some(&listed("fast", "Fast"))
    });

    // Unasked and unanswered, an install asks no host and writes nothing.
    let consent = run.consent("fast");
    run.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        false,
    ));
    // Not installed, it cannot be chosen.
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    let settled = run.settled();
    assert_eq!(settled.builds.cards.get(1), Some(&listed("fast", "Fast")));
    assert_eq!(settled.builds.chosen, 0);
    assert_eq!(asked.load(Ordering::SeqCst), 0, "a host was asked");
    assert!(!fixture.data().join(folder("fast")).exists());
    assert_eq!(fixture.settings().build, None);
    assert_eq!(fixture.warned(), BTreeSet::new());

    install_fast(&mut run, "v1");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.warned(), BTreeSet::from(["fast".to_owned()]));
    // Installed, larp's official release is still the one Play starts.
    assert_eq!(run.settled().builds.chosen, 0);

    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);
    assert_eq!(fixture.settings().build.as_deref(), Some("fast"));
    // Back to larp's official release, and to Fast again.
    run.handle(Event::ChooseBuild(BuildRef::Official));
    run.until("larp chosen", |screen| screen.builds.chosen == 0);
    assert_eq!(fixture.settings().build, None);
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);

    drop(run);
    let mut run = start();
    let screen = run.until("Fast chosen after a restart", |screen| {
        screen.builds.cards.get(1) == Some(&installed("v1"))
    });
    assert_eq!(screen.builds.chosen, 1);
}

/// Play with the chosen build's files gone from the disk is refused with a sentence that
/// names it, starts nothing and keeps the choice.
#[test]
fn play_with_the_chosen_builds_files_gone_is_refused_with_its_name() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    ));
    run.ready();
    install_fast(&mut run, "v1");
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);

    fs::remove_dir_all(fixture.data().join(folder("fast"))).expect("remove Fast's files");
    run.handle(Event::Play);
    // The Builds page is told too: its card no longer says installed. A screen that the check
    // after the choice draws while the folder goes says that files are missing, on a card that
    // still says installed.
    let refused = run.until("Play refused, Fast not installed on its card", |screen| {
        let card = screen.builds.cards.get(1);
        card.is_some_and(|card| !card.installed)
    });
    assert_eq!(
        refused.stage,
        Stage::Failed(
            "Fast isn't installed. Install it on the Builds page, or pick another build.".into()
        )
    );
    assert_eq!(fixture.prepared(), None, "the setup ran");
    assert_eq!(refused.builds.chosen, 1);
    assert_eq!(fixture.settings().build.as_deref(), Some("fast"));
}

/// Play with a recorded program file of the chosen build damaged is refused by name; the build
/// stays installed on its card with a fresh install on offer, and that install repairs it.
#[test]
fn play_with_a_damaged_chosen_build_refuses_and_installing_repairs_it() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    ));
    run.ready();
    install_fast(&mut run, "v1");
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);

    let program = fixture
        .data()
        .join(folder("fast"))
        .join("v1/files/bin/run.exe");
    let mut bytes = fs::read(&program).expect("the program file");
    bytes.push(b'x');
    fs::write(&program, bytes).expect("write another size");
    run.handle(Event::Play);
    let refused = run.until("Play refused", |screen| {
        matches!(screen.stage, Stage::Failed(_))
    });
    assert_eq!(
        refused.stage,
        Stage::Failed("Fast's files are missing or changed. Repair it on the Builds page.".into())
    );
    let damaged = run.until("Fast still installed, an install on offer", |screen| {
        screen.builds.cards.get(1)
            == Some(&BuildCard {
                version: Some("v1".to_owned()),
                installed: true,
                offer: Some(BuildOffer {
                    version: "v1".to_owned(),
                    size: v1.release.size,
                    repair: true,
                    changed: false,
                }),
                ask_first: false,
                ..listed("fast", "Fast")
            })
    });
    assert_eq!(damaged.builds.chosen, 1);
    let consent = run.consent("fast");
    run.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    run.until("Fast installed again", |screen| {
        screen.builds.cards.get(1) == Some(&installed("v1"))
    });
    run.handle(Event::Play);
    run.until("Fast's step", |screen| {
        matches!(&screen.stage, Stage::Getting(getting) if getting.steps.iter().any(|step| step.name == "Fast v1"))
    });
    run.handle(Event::CancelGetting);
    run.until("the setup ended", |screen| {
        !matches!(screen.stage, Stage::Getting(_))
    });
}

/// The system check of the window carries the shader cache folder of the build the next start
/// uses.
#[cfg(target_os = "linux")]
#[test]
fn the_windows_check_carries_the_chosen_builds_shader_cache_folder() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    let mut parts = parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    );
    parts.check = Arc::new(move |needs: &Needs| {
        record
            .lock()
            .unwrap()
            .push(needs.nvidia_shader_cache.clone());
        Report {
            cards: Vec::new(),
            card: Some(card(Maker::Nvidia)),
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        }
    });
    let mut run = Run::start(parts);
    run.ready();
    install_fast(&mut run, "v1");
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);
    let expected = fixture
        .data()
        .join("game/cache/build-66617374/gl-shader-cache");
    run.until("the check of the chosen build", |_| {
        seen.lock().unwrap().last() == Some(&expected)
    });
    assert_eq!(seen.lock().unwrap().last(), Some(&expected));
}

/// With an installed build chosen, Play gets ready with that build in larp's place and
/// names it in the list of what it gets; with larp's official release chosen, larp's own.
#[test]
fn play_gets_the_chosen_build_ready_in_larps_place() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    ));
    run.ready();
    install_fast(&mut run, "v1");

    run.handle(Event::Play);
    run.until("Play ended", |screen| {
        matches!(screen.stage, Stage::Failed(_))
    });
    assert_eq!(fixture.prepared().as_deref(), Some("None"));

    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);
    run.handle(Event::Play);
    let getting = run.until(
        "Fast's step",
        |screen| matches!(&screen.stage, Stage::Getting(getting) if !getting.steps.is_empty()),
    );
    let Stage::Getting(getting) = getting.stage else {
        unreachable!("the screen waited for")
    };
    // It is installed, so nothing of it is left to download and its step is done from the start.
    assert_eq!(
        getting.steps,
        [Shown {
            name: "Fast v1".to_owned(),
            progress: Progress::Done,
        }]
    );
    run.until("Play ended", |screen| {
        matches!(screen.stage, Stage::Failed(_))
    });
    assert_eq!(fixture.prepared().as_deref(), Some("Some(\"fast v1\")"));
}

/// A release refused for its downloads says so under the card, naming the build and the
/// release, and the card keeps the state it had.
#[test]
fn a_release_refused_for_its_downloads_names_the_build_and_the_release() {
    let refusals: [(Refusal, &str); 2] = [
        (
            |build| LookupError::NoArchive {
                build: build.name.clone(),
                repository: build.repository.clone(),
                version: "v0.7.7".to_owned(),
            },
            "Fast v0.7.7 has no download to install.",
        ),
        (
            |build| LookupError::SeveralArchives {
                build: build.name.clone(),
                repository: build.repository.clone(),
                version: "v0.7.7".to_owned(),
                names: vec!["fast-a.zip".to_owned(), "fast-b.zip".to_owned()],
            },
            "Fast v0.7.7 has more than one download, and none is marked as the one to install.",
        ),
    ];
    for (refusal, sentence) in refusals {
        let fixture = Fixture::new();
        let v1 = served("v1", 100);
        let refused = Arc::new(AtomicBool::new(false));
        let look_up: Arc<LookUp> = {
            let (release, refused) = (v1.release.clone(), Arc::clone(&refused));
            Arc::new(move |build: &Build, _: &fetch::Cancel| {
                if refused.load(Ordering::SeqCst) {
                    Err(refusal(build))
                } else {
                    Ok(release.clone())
                }
            })
        };
        let mut run = Run::start(parts(
            &fixture,
            Some(Maker::Nvidia),
            updates(&fixture.folders.config, &[fast()]),
            look_up,
            installing(&[&v1]),
        ));
        run.until("Fast offered", |screen| screen.builds.cards.len() == 2);
        install_fast(&mut run, "v1");
        refused.store(true, Ordering::SeqCst);
        run.handle(Event::CheckBuilds);
        let screen = run.until(sentence, |screen| {
            screen
                .builds
                .cards
                .get(1)
                .is_some_and(|card| card.problem.is_some())
        });
        assert_eq!(
            screen.builds.cards.get(1),
            Some(&BuildCard {
                problem: Some(sentence.to_owned()),
                ..installed("v1")
            })
        );
    }
}

/// CHECK FOR UPDATES asks the build's repository and offers the newer release with its
/// version and size; its update asks nothing more and replaces the build once it is whole.
#[test]
fn a_newer_release_is_offered_and_its_update_replaces_the_build_once_whole() {
    let fixture = Fixture::new();
    let (v1, v2) = (served("v1", 100), served("v2", 200));
    let current = Arc::new(Mutex::new(v1.release.clone()));
    let asked = Arc::new(AtomicUsize::new(0));
    let look_up: Arc<LookUp> = {
        let (current, asked) = (Arc::clone(&current), Arc::clone(&asked));
        Arc::new(move |_: &Build, _: &fetch::Cancel| {
            asked.fetch_add(1, Ordering::SeqCst);
            Ok(current.lock().expect("the newest release").clone())
        })
    };
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        look_up,
        installing(&[&v1, &v2]),
    ));
    run.until("Fast offered", |screen| screen.builds.cards.len() == 2);
    install_fast(&mut run, "v1");

    *current.lock().expect("the newest release") = v2.release.clone();
    run.handle(Event::CheckBuilds);
    let offered = run.until("the update offered", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.offer.is_some())
            && !screen.builds.checking
    });
    assert_eq!(
        offered.builds.cards.get(1),
        Some(&BuildCard {
            offer: Some(BuildOffer {
                version: "v2".to_owned(),
                size: v2.release.size,
                repair: false,
                changed: false,
            }),
            ..installed("v1")
        })
    );
    assert_eq!(asked.load(Ordering::SeqCst), 2);

    // Its warning was answered once: the update asks nothing, and takes the release found.
    let consent = run.consent("fast");
    run.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        false,
    ));
    run.until("Fast updated", |screen| {
        screen.builds.cards.get(1) == Some(&installed("v2"))
    });
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(
        fs::read(
            fixture
                .data()
                .join(folder("fast"))
                .join("v2/files/bin/run.exe")
        )
        .expect("v2's exe"),
        b"run v2"
    );
    assert!(
        !fixture.data().join(folder("fast")).join("v1").exists(),
        "v1 stays"
    );
}

#[test]
fn manual_receipts_use_the_install_even_before_the_card_and_survive_removal() {
    use crate::engine::saves::{Build as SavedBuild, Kind, Saves};
    use crate::ui::{SaveAction, SaveState};

    let fixture = Fixture::new();
    let release = served("v7", 100);
    let parts = || {
        parts(
            &fixture,
            Some(Maker::Nvidia),
            updates(&fixture.folders.config, &[fast()]),
            finding(&release.release, &Arc::default()),
            installing(&[&release]),
        )
    };
    let mut run = Run::start(parts());
    run.ready();
    install_fast(&mut run, "v7");
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);
    drop(run);
    let (sender, receiver) = mpsc::channel();
    let mut worker = Worker::new(parts(), Box::new(|_| {}), sender);
    worker.open_state();
    let slot = fixture.data().join("game/data/00000000/saves/slot");
    fs::create_dir_all(slot.parent().unwrap()).unwrap();
    fs::write(&slot, b"first").unwrap();
    worker.event(Event::OpenSaves);
    worker.show();
    let receive = |worker: &mut Worker| loop {
        if let Message::Saves(number, answer) = receiver.recv_timeout(WAIT).unwrap() {
            worker.saves_answered(number, *answer);
            worker.show();
            assert_eq!(worker.screen.saves.state, SaveState::Ready);
            break;
        }
    };
    receive(&mut worker);
    assert_eq!(worker.screen.builds.chosen, 1);
    assert_eq!(worker.screen.builds.cards[1].version, None);
    let manual = |worker: &mut Worker| {
        let request = worker.screen.saves.request;
        worker.event(Event::Saves(request, SaveAction::Backup));
        receive(worker);
        let state = worker.state.as_mut().unwrap();
        let store = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
        store.list().unwrap()
    };
    let build = |version: &str| SavedBuild {
        id: Some("fast".into()),
        name: "Fast".into(),
        version: version.into(),
        repository: None,
    };
    let first = manual(&mut worker);
    assert_eq!(first[0].kind, Kind::Manual);
    assert_eq!(first[0].build, build("v7"));
    worker.look_at_builds();
    loop {
        if let Message::BuildsSeen(number, seen) = receiver.recv_timeout(WAIT).unwrap() {
            worker.builds_seen(number, seen);
            worker.show();
            break;
        }
    }
    assert_eq!(worker.screen.builds.cards[1], installed("v7"));
    let data = worker.state.as_mut().unwrap().judge().unwrap();
    let entry = worker
        .updates
        .as_ref()
        .unwrap()
        .with_lists(|lists| lists.current().builds[0].clone());
    engine_builds::remove(&data, &entry).unwrap();
    fs::write(&slot, b"second").unwrap();
    let after = manual(&mut worker);
    assert_eq!(after[1..], first);
    assert_eq!(after[0].kind, Kind::Manual);
    assert_eq!(after[0].build, build("unknown"));
    assert_eq!(
        fs::read(after[0].contents().join("saves/slot")).unwrap(),
        b"second"
    );
    assert_eq!(
        fs::read(after[1].contents().join("saves/slot")).unwrap(),
        b"first"
    );
    worker.event(Event::ChooseBuild(BuildRef::Official));
    worker.show();
    receive(&mut worker);
    let absent = manual(&mut worker);
    assert_eq!(absent[0].build, SavedBuild::official("unknown"));
    assert_eq!(absent[1..], after);
    // The list names a version only where one is known.
    let rows = worker.screen.saves.rows.iter();
    let details: Vec<&str> = rows.map(|row| row.detail.as_str()).collect();
    assert_eq!(details, ["Manual larp", "Manual Fast", "Manual Fast v7"]);
    let updates = worker.updates.as_deref().unwrap();
    let official = Files::for_start_official(updates, None, &worker.more)
        .unwrap()
        .larp;
    let folder = fixture.data().join("tools/larp").join(OFFICIAL);
    fs::create_dir_all(folder.join("files/bin")).unwrap();
    fs::write(folder.join("files/bin/larp.exe"), b"MZ").unwrap();
    let record = json!({"sha256": official.sha256, "kind": "Zip", "entries": []});
    fs::write(folder.join("record.json"), record.to_string()).unwrap();
    assert!(fetch::is_complete(fixture.data(), &official));
    fs::write(&slot, b"official").unwrap();
    let present = manual(&mut worker);
    assert_eq!(present[0].build, SavedBuild::official(OFFICIAL));
    assert_eq!(present[1..], absent);
    assert_eq!(
        fs::read(present[0].contents().join("saves/slot")).unwrap(),
        b"official"
    );
    worker.quit();
}

/// REMOVE removes only that build's files, keeps the saves, the other builds and the choice.
#[test]
fn a_removed_build_takes_only_its_own_files_and_the_choice_stays() {
    use crate::engine::saves::Saves;
    use crate::engine::state::State;

    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let wide = entry("wide", "Wide", &[], &[]);
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast(), wide]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    ));
    run.until("Fast offered", |screen| screen.builds.cards.len() == 3);
    install_fast(&mut run, "v1");
    let consent = run.consent("wide");
    run.handle(Event::InstallBuild(
        BuildRef::Id("wide".to_owned()),
        consent,
        true,
    ));
    run.until("Wide installed", |screen| {
        screen
            .builds
            .cards
            .get(2)
            .is_some_and(|card| card.installed)
    });
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);
    let saves = fixture.data().join("game/data/00000000/saves");
    fs::create_dir_all(&saves).expect("make the saves");
    fs::write(saves.join("save-1"), b"a save").expect("write a save");
    run.handle(Event::OpenSaves);
    let saves_page = run.until("saves page", |screen| {
        screen.page == crate::ui::Page::Saves && screen.saves.state == crate::ui::SaveState::Ready
    });
    run.handle(Event::Saves(
        saves_page.saves.request,
        crate::ui::SaveAction::Private(true),
    ));
    let private = run.until("Fast's own saves", |screen| {
        screen.saves.private && screen.saves.state == crate::ui::SaveState::Ready
    });
    assert_eq!(private.saves.stored, ["Fast"]);
    let own = fixture
        .data()
        .join("save-store/00000000/sets/build-66617374/00000000/saves/save-1");
    assert_eq!(fs::read(&own).expect("the copied save"), b"a save");

    let consent = run.consent("fast");
    run.handle(Event::RemoveBuild(BuildRef::Id("fast".to_owned()), consent));
    let removed = run.until("Fast removed", |screen| {
        screen.builds.cards.get(1)
            == Some(&BuildCard {
                offer: Some(BuildOffer {
                    version: "v1".to_owned(),
                    size: v1.release.size,
                    repair: false,
                    changed: false,
                }),
                ask_first: false,
                ..listed("fast", "Fast")
            })
    });
    assert_eq!(removed.builds.chosen, 1);
    assert_eq!(fixture.settings().build.as_deref(), Some("fast"));
    assert!(!fixture.data().join(folder("fast")).exists());
    assert!(fixture.data().join(folder("wide")).exists());
    assert_eq!(
        removed.builds.cards.get(2).map(|card| card.installed),
        Some(true)
    );
    assert_eq!(fs::read(saves.join("save-1")).expect("the save"), b"a save");
    install_fast(&mut run, "v1");
    drop(run);
    let mut state = State::open(fixture.folders).unwrap();
    let store = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    assert!(store.is_private());
    assert_eq!(store.inspect().unwrap().stored, ["fast"]);
    assert_eq!(fs::read(&own).expect("the stored save"), b"a save");
}

/// G-5: a game folder gone while a build is being installed leaves the install's sentence
/// beside Play, not the folder's line.
#[test]
fn a_gone_game_folder_does_not_hide_a_build_being_installed() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let waiting: Arc<InstallBuild> = Arc::new(
        |_: &DataFolder,
         _: &Build,
         _: &Release,
         cancel: &fetch::Cancel,
         _: &mut dyn FnMut(Fetched)| {
            while !cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(10));
            }
            Err(InstallError::Cancelled)
        },
    );
    let mut parts = parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(
            &fixture.folders.config,
            &[fast(), entry("wide", "Wide", &[], &[])],
        ),
        finding(&v1.release, &Arc::default()),
        waiting,
    );
    parts.look = Arc::new(find::Gone::look);
    let game = fixture.root.path().join("game");
    fs::rename(&game, fixture.root.path().join("game-aside")).expect("rename the game away");
    let expected = "The game folder isn't there: ~/game. Connect its drive or choose it again.";
    let mut run = Run::start(parts);
    run.until("the folder's line and the cards", |screen| {
        screen.stage == Stage::Blocked(expected.to_owned()) && !screen.builds.cards.is_empty()
    });
    let fast = run.consent("fast");
    run.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        fast,
        true,
    ));
    let underway = run.until("the install under way", |screen| {
        screen.stage == Stage::Blocked("A build is being installed or removed.".to_owned())
    });
    assert_eq!(
        underway.stage,
        Stage::Blocked("A build is being installed or removed.".to_owned())
    );
    run.handle(Event::CancelBuild);
    run.until("the install ended", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .and_then(|card| card.work)
            .is_none()
    });
}

/// A cancelled install leaves the build as it was; while it runs Play waits and
/// says why, and no other install or removal can start.
#[test]
fn a_cancelled_install_leaves_the_build_as_it_was_and_play_waits_for_it() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let waiting: Arc<InstallBuild> = Arc::new(
        |_: &DataFolder,
         _: &Build,
         _: &Release,
         cancel: &fetch::Cancel,
         progress: &mut dyn FnMut(Fetched)| {
            progress(Fetched {
                step: Step::Downloading,
                done: 5,
                total: 10,
            });
            while !cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(10));
            }
            Err(InstallError::Cancelled)
        },
    );
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(
            &fixture.folders.config,
            &[fast(), entry("wide", "Wide", &[], &[])],
        ),
        finding(&v1.release, &Arc::default()),
        waiting,
    ));
    run.ready();
    let fast = run.consent("fast");
    let wide = run.consent("wide");
    run.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        fast,
        true,
    ));
    let underway = run.until("the download under way", |screen| {
        screen.builds.cards.get(1).and_then(|card| card.work)
            == Some(BuildWork::Installing(Progress::Active {
                done: 5,
                total: 10,
            }))
    });
    assert_eq!(
        underway.stage,
        Stage::Blocked("A build is being installed or removed.".into())
    );
    run.handle(Event::Play);
    run.handle(Event::InstallBuild(
        BuildRef::Id("wide".to_owned()),
        wide,
        true,
    ));
    let settled = run.settled();
    assert_eq!(fixture.prepared(), None, "Play started the setup");
    assert_eq!(settled.builds.cards.get(2).and_then(|card| card.work), None);

    run.handle(Event::CancelBuild);
    let after = run.until("the install ended", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.work.is_none())
    });
    assert_eq!(
        after.builds.cards.get(1),
        Some(&BuildCard {
            offer: Some(BuildOffer {
                version: "v1".to_owned(),
                size: v1.release.size,
                repair: false,
                changed: false,
            }),
            ask_first: false,
            ..listed("fast", "Fast")
        })
    );
    assert!(!fixture.data().join(folder("fast")).exists());
    assert!(
        !matches!(after.stage, Stage::Blocked(_)),
        "{:?}",
        after.stage
    );
}

/// While Play gets the game ready, builds are not installed, removed or checked, and the
/// page says why; once it ended they can be again.
#[test]
fn while_play_gets_ready_builds_do_not_change_and_say_why() {
    fn waits(
        _: &DataFolder,
        _: &Files,
        _: &Host,
        cancel: &fetch::Cancel,
        _: &mut dyn FnMut(setup::Event),
    ) -> Result<Ready, SetupError> {
        while !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(10));
        }
        Err(SetupError::Cancelled)
    }
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let mut run = Run::start(Parts {
        prepare: waits,
        ..parts(
            &fixture,
            Some(Maker::Nvidia),
            updates(&fixture.folders.config, &[fast()]),
            finding(&v1.release, &asked),
            installing(&[&v1]),
        )
    });
    run.ready();
    let consent = run.consent("fast");
    run.handle(Event::Play);
    let getting = run.until("getting ready", |screen| {
        matches!(screen.stage, Stage::Getting(_))
    });
    assert_eq!(
        getting.builds.unavailable.as_deref(),
        Some("Builds can't change while the game is getting ready.")
    );
    run.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    run.handle(Event::CheckBuilds);
    let settled = run.settled();
    assert_eq!(asked.load(Ordering::SeqCst), 0, "a host was asked");
    assert_eq!(settled.builds.cards.get(1), Some(&listed("fast", "Fast")));
    assert!(!settled.builds.checking);
    assert_eq!(fixture.warned(), BTreeSet::new());

    run.handle(Event::CancelGetting);
    let ended = run.until("the setup ended", |screen| {
        !matches!(screen.stage, Stage::Getting(_))
    });
    assert_eq!(ended.builds.unavailable, None);
}

/// While an install looks up its release, its card shows the work, Play waits, another
/// install or removal waits, and Cancel stops it.
#[test]
fn an_install_looking_up_its_release_shows_the_work_and_can_be_cancelled() {
    let fixture = Fixture::new();
    let asked = Arc::new(AtomicUsize::new(0));
    let look_up: Arc<LookUp> = {
        let asked = Arc::clone(&asked);
        Arc::new(
            move |_: &Build, cancel: &fetch::Cancel| -> Result<Release, LookupError> {
                asked.fetch_add(1, Ordering::SeqCst);
                while !cancel.is_cancelled() {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(LookupError::Cancelled)
            },
        )
    };
    let never_installs: Arc<InstallBuild> = Arc::new(
        |_: &DataFolder,
         _: &Build,
         _: &Release,
         _: &fetch::Cancel,
         _: &mut dyn FnMut(Fetched)|
         -> Result<engine_builds::Installed, InstallError> { Err(InstallError::Cancelled) },
    );
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(
            &fixture.folders.config,
            &[fast(), entry("wide", "Wide", &[], &[])],
        ),
        look_up,
        never_installs,
    ));
    run.ready();
    let fast = run.consent("fast");
    let wide = run.consent("wide");
    run.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        fast,
        true,
    ));
    let underway = run.until("the look-up under way", |screen| {
        screen.builds.cards.get(1).and_then(|card| card.work) == Some(BuildWork::Starting)
    });
    assert_eq!(
        underway.stage,
        Stage::Blocked("A build is being installed or removed.".into())
    );
    // Another install or a removal waits for this one.
    run.handle(Event::InstallBuild(
        BuildRef::Id("wide".to_owned()),
        wide.clone(),
        true,
    ));
    run.handle(Event::RemoveBuild(BuildRef::Id("wide".to_owned()), wide));
    let settled = run.settled();
    assert_eq!(
        asked.load(Ordering::SeqCst),
        1,
        "a second look-up was asked"
    );
    assert_eq!(settled.builds.cards.get(2).and_then(|card| card.work), None);

    run.handle(Event::CancelBuild);
    let after = run.until("the install ended", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.work.is_none())
    });
    assert_eq!(
        after.builds.cards.get(1),
        Some(&BuildCard {
            ask_first: false,
            ..listed("fast", "Fast")
        })
    );
    assert!(!fixture.data().join(folder("fast")).exists());
    assert!(
        !matches!(after.stage, Stage::Blocked(_)),
        "{:?}",
        after.stage
    );
}

/// A failed install says why under the card and keeps the build as it was.
#[test]
fn a_failed_install_says_why_and_keeps_the_build_as_it_was() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let failing: Arc<InstallBuild> = Arc::new(
        |_: &DataFolder, _: &Build, _: &Release, _: &fetch::Cancel, _: &mut dyn FnMut(Fetched)| {
            Err(InstallError::DiskFull {
                path: std::path::PathBuf::from("data"),
            })
        },
    );
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        failing,
    ));
    run.ready();
    let consent = run.consent("fast");
    run.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let failed = run.until("the install failed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.problem.is_some())
    });
    assert_eq!(
        failed.builds.cards.get(1),
        Some(&BuildCard {
            offer: Some(BuildOffer {
                version: "v1".to_owned(),
                size: v1.release.size,
                repair: false,
                changed: false,
            }),
            ask_first: false,
            problem: Some(
                "The drive filled up while getting Fast. Free some space, then try again."
                    .to_owned()
            ),
            ..listed("fast", "Fast")
        })
    );
    assert!(!fixture.data().join(folder("fast")).exists());
}

/// With the folders held by another launcher, the Builds page says why it cannot change.
#[test]
fn the_builds_page_says_why_when_another_launcher_holds_the_folders() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut first = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    ));
    first.ready();
    let mut second = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    ));
    let blocked = second.until("the second window", |screen| {
        matches!(screen.stage, Stage::Blocked(_))
    });
    let Stage::Blocked(sentence) = blocked.stage else {
        unreachable!("the screen waited for")
    };
    second.handle(Event::OpenBuilds);
    let page = second.until("the Builds page", |screen| screen.page == Page::Builds);
    assert_eq!(page.builds.unavailable.as_deref(), Some(sentence.as_str()));

    let consent = consent_for(&page, "fast");
    second.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let settled = second.settled();
    assert_eq!(settled.builds.cards.get(1).and_then(|card| card.work), None);
    assert!(!fixture.data().join(folder("fast")).exists());
    assert_eq!(fixture.warned(), BTreeSet::new());
    drop(second);
    drop(first);
}

/// A control letter in the chosen build's id from the settings file is printed plain.
#[test]
fn a_control_letter_in_a_chosen_builds_id_is_printed_plain() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings.build = Some("fa\nst".to_owned());
    settings
        .save(&fixture.folders.config)
        .expect("save the settings");
    let v1 = served("v1", 100);
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    ));
    run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    });
    run.handle(Event::Play);
    let refused = run.until("Play refused", |screen| {
        matches!(screen.stage, Stage::Failed(_))
    });
    assert_eq!(
        refused.stage,
        Stage::Failed("fa\u{fffd}st is no longer offered. Pick another build.".into())
    );
    assert_eq!(fixture.settings().build.as_deref(), Some("fa\nst"));
}

type Answer = Result<Release, LookupError>;

/// A look-up whose call number `gated` tells the test and waits for the answer it sends; every
/// other call answers at once from `immediate`.
struct Scripted {
    look_up: Arc<LookUp>,
    started: mpsc::Receiver<()>,
    answer: mpsc::Sender<Answer>,
    calls: Arc<AtomicUsize>,
}

fn scripted(gated: usize, immediate: impl Fn(usize) -> Answer + Send + Sync + 'static) -> Scripted {
    let calls = Arc::new(AtomicUsize::new(0));
    let (started_tx, started) = mpsc::channel();
    let (answer, answer_rx) = mpsc::channel();
    let started_tx = Arc::new(Mutex::new(started_tx));
    let answer_rx = Arc::new(Mutex::new(Some(answer_rx)));
    let seen = Arc::clone(&calls);
    let look_up: Arc<LookUp> = Arc::new(move |_: &Build, _: &fetch::Cancel| -> Answer {
        let call = seen.fetch_add(1, Ordering::SeqCst);
        if call == gated {
            let _ = started_tx.lock().expect("the started sender").send(());
            let receiver = answer_rx
                .lock()
                .expect("the answer gate")
                .take()
                .expect("one gated call");
            return receiver.recv().expect("the test's answer");
        }
        immediate(call)
    });
    Scripted {
        look_up,
        started,
        answer,
        calls,
    }
}

/// A choice names the build it was made for across a refresh that reorders the cards, and
/// a build the list dropped or that is not installed is never taken for another.
#[test]
fn a_choice_after_a_list_refresh_names_the_build_it_was_made_for() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let twin = |id: &str| entry(id, "Twin", &[], &[]);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[twin("one"), twin("two")]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    );
    let screen = direct.screen();
    assert_eq!(screen.builds.cards.len(), 3);
    assert_eq!(screen.builds.cards[1].name, "Twin");
    assert_eq!(screen.builds.cards[2].name, "Twin");
    let consent_one = consent_for(&screen, "one");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("one".to_owned()),
        consent_one,
        true,
    ));
    direct.pump("one installed", |screen| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id("one".to_owned()) && card.installed)
    });
    let screen = direct.screen();
    let consent_two = consent_for(&screen, "two");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("two".to_owned()),
        consent_two,
        true,
    ));
    let screen = direct.pump("two installed", |screen| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id("two".to_owned()) && card.installed)
    });
    assert_eq!(screen.builds.cards[1].id, BuildRef::Id("one".to_owned()));
    assert_eq!(screen.builds.cards[2].id, BuildRef::Id("two".to_owned()));

    // The list now names the two builds in the other order.
    direct.swap_list(updates(
        &fixture.folders.config,
        &[twin("two"), twin("one")],
    ));
    let screen = direct.screen();
    assert_eq!(screen.builds.cards[1].id, BuildRef::Id("two".to_owned()));
    assert_eq!(screen.builds.cards[2].id, BuildRef::Id("one".to_owned()));
    assert_eq!(screen.builds.chosen, 0);

    direct.handle(Event::ChooseBuild(BuildRef::Id("one".to_owned())));
    let screen = direct.pump("one chosen", |screen| screen.builds.chosen == 2);
    assert_eq!(screen.builds.cards[2].id, BuildRef::Id("one".to_owned()));
    assert_eq!(fixture.settings().build.as_deref(), Some("one"));

    // The list drops "one": choosing it changes nothing, and neither does a build it never named.
    direct.swap_list(updates(&fixture.folders.config, &[twin("two")]));
    let screen = direct.screen();
    assert!(screen.builds.cards.iter().any(|card| {
        card.id == BuildRef::Id("one".to_owned()) && card.source == BuildSource::Unlisted
    }));
    assert_eq!(screen.builds.chosen, 2);
    direct.handle(Event::ChooseBuild(BuildRef::Id("one".to_owned())));
    direct.handle(Event::ChooseBuild(BuildRef::Id("ghost".to_owned())));
    let screen = direct.screen();
    assert_eq!(screen.builds.chosen, 2);
    assert_eq!(fixture.settings().build.as_deref(), Some("one"));

    direct.handle(Event::ChooseBuild(BuildRef::Official));
    let screen = direct.pump("official chosen", |screen| screen.builds.chosen == 0);
    assert_eq!(screen.builds.cards[0].id, BuildRef::Official);
    assert_eq!(fixture.settings().build, None);
    direct.handle(Event::ChooseBuild(BuildRef::Id("one".to_owned())));
    let screen = direct.screen();
    assert_eq!(screen.builds.chosen, 0);
    assert_eq!(fixture.settings().build, None);
}

/// A confirmation whose build the list replaced at its place installs neither the old
/// build nor the new one, leaves the new one's warning unanswered, and a current confirmation
/// works.
#[test]
fn a_stale_consent_after_a_list_refresh_installs_nothing_and_a_fresh_one_installs() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[entry("fast", "Fast", &[], &[])]),
        finding(&v1.release, &asked),
        installing(&[&v1]),
    );
    let screen = direct.screen();
    let stale = consent_for(&screen, "fast");
    assert_ne!(stale, "");
    // The list replaces Fast with another build of the same display name at its place.
    direct.swap_list(updates(
        &fixture.folders.config,
        &[entry("other", "Fast", &[], &[])],
    ));
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        stale.clone(),
        true,
    ));
    let screen = direct.screen();
    assert_eq!(asked.load(Ordering::SeqCst), 0, "a host was asked");
    assert!(direct.worker.shelf.work.is_none());
    assert_eq!(fixture.warned(), BTreeSet::new());
    assert_eq!(fixture.settings().build, None);
    assert!(!fixture.data().join(folder("fast")).exists());
    assert!(!fixture.data().join(folder("other")).exists());
    let card = &screen.builds.cards[1];
    assert_eq!(card.id, BuildRef::Id("other".to_owned()));
    assert!(card.ask_first);
    assert!(!card.installed);
    // The old token cannot act on the new card either.
    direct.handle(Event::InstallBuild(
        BuildRef::Id("other".to_owned()),
        stale,
        true,
    ));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert!(direct.worker.shelf.work.is_none());

    let consent = consent_for(&screen, "other");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("other".to_owned()),
        consent,
        true,
    ));
    let screen = direct.pump("Other installed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed && !card.ask_first)
    });
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(screen.builds.cards[1].version.as_deref(), Some("v1"));
    assert_eq!(fixture.warned(), BTreeSet::from(["other".to_owned()]));
    assert!(fixture.data().join(folder("other")).exists());
    assert!(!fixture.data().join(folder("fast")).exists());
}

/// A card-maker refresh that drops a build from the offered cards leaves a question about
/// it unable to install or remove anything; the build now offered still works and the other
/// build's files stay.
#[test]
fn a_stale_consent_after_a_card_maker_refresh_acts_on_nothing_and_a_current_one_removes_its_build()
{
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let builds = [
        entry("pad", "Pad", &["amd"], &[]),
        entry("plain", "Plain", &[], &[]),
    ];
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Amd),
        updates(&fixture.folders.config, &builds),
        finding(&v1.release, &asked),
        installing(&[&v1]),
    );
    let screen = direct.screen();
    assert_eq!(screen.builds.cards.len(), 3);
    let consent_pad = consent_for(&screen, "pad");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("pad".to_owned()),
        consent_pad.clone(),
        true,
    ));
    direct.pump("Pad installed", |screen| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id("pad".to_owned()) && card.installed)
    });
    let screen = direct.screen();
    let consent_plain = consent_for(&screen, "plain");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("plain".to_owned()),
        consent_plain,
        true,
    ));
    direct.pump("Plain installed", |screen| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id("plain".to_owned()) && card.installed)
    });

    // The card maker changes to NVIDIA: Pad turns gray with its reason and Plain still fits.
    direct.worker.known_card = Some(card(Maker::Nvidia));
    direct.worker.report.as_mut().unwrap().card = Some(card(Maker::Nvidia));
    let screen = direct.screen();
    assert_eq!(screen.builds.cards.len(), 3);
    assert_eq!(screen.builds.cards[1].id, BuildRef::Id("plain".to_owned()));
    assert_eq!(screen.builds.cards[2].id, BuildRef::Id("pad".to_owned()));
    assert!(screen.builds.cards[2].gray);
    assert_eq!(screen.builds.cards[2].reason, "Made for AMD cards.");
    let asked_before = asked.load(Ordering::SeqCst);
    // A question opened for Pad before the refresh cannot install or remove it now.
    direct.handle(Event::InstallBuild(
        BuildRef::Id("pad".to_owned()),
        consent_pad.clone(),
        true,
    ));
    direct.handle(Event::RemoveBuild(
        BuildRef::Id("pad".to_owned()),
        consent_pad,
    ));
    let screen = direct.screen();
    assert_eq!(asked.load(Ordering::SeqCst), asked_before);
    assert!(direct.worker.shelf.work.is_none());
    assert!(fixture.data().join(folder("pad")).join("v1").exists());
    assert!(fixture.data().join(folder("plain")).join("v1").exists());
    assert_eq!(
        fixture.warned(),
        BTreeSet::from(["pad".to_owned(), "plain".to_owned()])
    );
    assert_eq!(screen.builds.cards[1].id, BuildRef::Id("plain".to_owned()));
    assert!(screen.builds.cards[1].installed);
    assert!(!screen.builds.cards[1].ask_first);

    // Plain's current consent removes Plain and keeps Pad's files.
    let consent_plain = consent_for(&screen, "plain");
    direct.handle(Event::RemoveBuild(
        BuildRef::Id("plain".to_owned()),
        consent_plain,
    ));
    direct.pump("Plain removed", |screen| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id("plain".to_owned()) && !card.installed)
    });
    assert!(!fixture.data().join(folder("plain")).exists());
    assert!(fixture.data().join(folder("pad")).join("v1").exists());
    assert_eq!(
        fixture.warned(),
        BTreeSet::from(["pad".to_owned(), "plain".to_owned()])
    );
}

/// A stale consent after the build's source, executable or install target changed does
/// nothing; a fresh consent from the card now shown still installs.
#[test]
fn a_stale_consent_after_the_source_executable_or_target_changes_does_nothing() {
    // The source changed under the same id.
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let first = entry("fast", "Fast", &[], &[]);
    let mut moved = first.clone();
    moved["repository"] = json!("https://forge.example/maker/fast-moved");
    let mut moved_again = moved.clone();
    moved_again["repository"] = json!("https://forge.example/maker/fast-again");
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[first]),
        finding(&v1.release, &asked),
        installing(&[&v1]),
    );
    let screen = direct.screen();
    let stale = consent_for(&screen, "fast");
    direct.swap_list(updates(&fixture.folders.config, &[moved]));
    // The source changed before any card was shown again.
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        stale.clone(),
        true,
    ));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert!(direct.worker.shelf.work.is_none());
    assert_eq!(fixture.warned(), BTreeSet::new());
    // And after the card shows its new source.
    let screen = direct.screen();
    let fresh = consent_for(&screen, "fast");
    assert_ne!(fresh, stale);
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        stale,
        true,
    ));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert!(direct.worker.shelf.work.is_none());
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        fresh.clone(),
        true,
    ));
    let screen = direct.pump("Fast installed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed)
    });
    assert_eq!(screen.builds.cards[1].id, BuildRef::Id("fast".to_owned()));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.warned(), BTreeSet::from(["fast".to_owned()]));
    // A remove consent goes stale the same way when the source changes under it.
    direct.swap_list(updates(&fixture.folders.config, &[moved_again]));
    direct.handle(Event::RemoveBuild(BuildRef::Id("fast".to_owned()), fresh));
    assert!(direct.worker.shelf.work.is_none());
    let previous = fixture.data().join(folder("fast-moved"));
    assert!(previous.join("v1").exists());
    let screen = direct.screen();
    assert_eq!(screen.builds.cards[1], listed("fast", "Fast"));
    let fresh = consent_for(&screen, "fast");
    direct.handle(Event::RemoveBuild(BuildRef::Id("fast".to_owned()), fresh));
    assert!(direct.worker.shelf.work.is_none());
    assert_eq!(
        fs::read(previous.join("v1/files/bin/run.exe")).unwrap(),
        b"run v1"
    );
    let mut original = fast();
    original["repository"] = json!("https://forge.example/maker/fast-moved");
    direct.swap_list(updates(&fixture.folders.config, &[original]));
    direct.worker.look_at_builds();
    let screen = direct.pump("Fast available again", |screen| {
        screen.builds.cards[1].installed
    });
    let fresh = consent_for(&screen, "fast");
    direct.handle(Event::RemoveBuild(BuildRef::Id("fast".to_owned()), fresh));
    direct.pump("Fast removed from the moved source", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| !card.installed)
    });
    assert!(!previous.exists());
    drop(direct);

    // The executable changed under the same id.
    let fixture = Fixture::new();
    let v1 = served_of(
        "v1",
        100,
        &[
            ("bin/run.exe", b"run".as_slice()),
            ("bin/other.exe", b"other".as_slice()),
        ],
    );
    let asked = Arc::new(AtomicUsize::new(0));
    let first = entry("fast", "Fast", &[], &[]);
    let mut other = first.clone();
    other["executable"] = json!("bin/other.exe");
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[first]),
        finding(&v1.release, &asked),
        installing(&[&v1]),
    );
    let screen = direct.screen();
    let stale = consent_for(&screen, "fast");
    direct.swap_list(updates(&fixture.folders.config, &[other]));
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        stale.clone(),
        true,
    ));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert!(direct.worker.shelf.work.is_none());
    let screen = direct.screen();
    let fresh = consent_for(&screen, "fast");
    assert_ne!(fresh, stale);
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        stale,
        true,
    ));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        fresh,
        true,
    ));
    let screen = direct.pump("Fast installed at its new executable", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed)
    });
    assert_eq!(screen.builds.cards[1].version.as_deref(), Some("v1"));
    assert!(
        fixture
            .data()
            .join(folder("other-exe"))
            .join("v1/files/bin/other.exe")
            .exists()
    );
    assert_eq!(fixture.warned(), BTreeSet::from(["fast".to_owned()]));
    drop(direct);

    // The install target (the data folder) changed.
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[entry("fast", "Fast", &[], &[])]),
        finding(&v1.release, &asked),
        installing(&[&v1]),
    );
    let screen = direct.screen();
    let stale = consent_for(&screen, "fast");
    let other_data = fixture.root.path().join("other-data");
    direct.worker.change_data_folder(Some(other_data.clone()));
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        stale.clone(),
        true,
    ));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert!(direct.worker.shelf.work.is_none());
    assert_eq!(fixture.warned(), BTreeSet::new());
    let screen = direct.screen();
    let fresh = consent_for(&screen, "fast");
    assert_ne!(fresh, stale);
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        fresh,
        true,
    ));
    let screen = direct.pump("Fast installed in the new data folder", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed)
    });
    assert_eq!(screen.builds.cards[1].version.as_deref(), Some("v1"));
    assert!(
        other_data
            .join(folder("fast"))
            .join("v1/files/bin/run.exe")
            .exists()
    );
    assert!(!fixture.data().join(folder("fast")).exists());
}

/// The fixture's data folder as the worker resolves it, with the test root canonical.
fn recorded_target(fixture: &Fixture) -> std::path::PathBuf {
    let root = fs::canonicalize(fixture.root.path()).expect("the test root");
    root.join("data")
}

/// Whether the screen names work under way.
fn has_unavailable(screen: &Screen) -> bool {
    screen
        .builds
        .unavailable
        .as_deref()
        .is_some_and(|sentence| !sentence.is_empty())
}

/// What a recorded look-up or install saw: the build's id and source, and for an install the
/// data folder it wrote into.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Recorded {
    id: String,
    repository: String,
    executable: String,
    target: Option<std::path::PathBuf>,
}

impl Recorded {
    /// What a call saw of `build`, with `target` for an install.
    fn of(build: &Build, target: Option<&Path>) -> Self {
        Self {
            id: build.id.clone(),
            repository: build.repository.clone(),
            executable: build.executable.clone(),
            target: target.map(Path::to_path_buf),
        }
    }

    /// What a call should see of the list entry `entry`, with `target` for an install.
    fn from_entry(entry: &Value, target: Option<&Path>) -> Self {
        Self {
            id: entry["id"].as_str().expect("the build's id").to_owned(),
            repository: entry["repository"]
                .as_str()
                .expect("the build's repository")
                .to_owned(),
            executable: entry["executable"]
                .as_str()
                .expect("the build's executable")
                .to_owned(),
            target: target.map(Path::to_path_buf),
        }
    }
}

/// Records every look-up and install it passes to a worker.
struct Recording {
    calls: Arc<Mutex<Vec<Recorded>>>,
}

impl Recording {
    fn new() -> Self {
        Self {
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// A look-up that records its build and finds `release`.
    fn look_up(&self, release: &Release) -> Arc<LookUp> {
        let calls = Arc::clone(&self.calls);
        let release = release.clone();
        Arc::new(
            move |build: &Build, _: &fetch::Cancel| -> Result<Release, LookupError> {
                calls
                    .lock()
                    .expect("the call log")
                    .push(Recorded::of(build, None));
                Ok(Release {
                    source: engine_builds::Source::of(build).key(),
                    ..release.clone()
                })
            },
        )
    }

    /// An install that records its build and data folder, then runs `real`.
    fn install(&self, real: Arc<InstallBuild>) -> Arc<InstallBuild> {
        let calls = Arc::clone(&self.calls);
        Arc::new(
            move |data: &DataFolder,
                  build: &Build,
                  release: &Release,
                  cancel: &fetch::Cancel,
                  progress: &mut dyn FnMut(Fetched)| {
                calls
                    .lock()
                    .expect("the call log")
                    .push(Recorded::of(build, Some(data.path())));
                real(data, build, release, cancel, progress)
            },
        )
    }

    /// A worker over `builds` recording every look-up and real install of `served`.
    fn direct(&self, fixture: &Fixture, builds: &[Value], served: &Served) -> Direct {
        self.direct_with(fixture, builds, served, installing(&[served]))
    }

    /// A worker over `builds` recording every look-up and install, with `install` in place of
    /// the real one.
    fn direct_with(
        &self,
        fixture: &Fixture,
        builds: &[Value],
        served: &Served,
        install: Arc<InstallBuild>,
    ) -> Direct {
        Direct::start(
            fixture,
            Some(Maker::Nvidia),
            updates(&fixture.folders.config, builds),
            self.look_up(&served.release),
            self.install(install),
        )
    }

    /// The look-ups and installs seen so far, in the order they ran.
    fn calls(&self) -> Vec<Recorded> {
        self.calls.lock().expect("the call log").clone()
    }
}

/// A consent taken before a pure reorder of the list still installs the build it was taken for
/// on its same source and target, and nothing is done to another build.
#[test]
fn a_consent_taken_before_a_reorder_installs_only_its_build() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let recording = Recording::new();
    let fast_build = fast();
    let wide_build = entry("wide", "Wide", &[], &[]);
    let mut direct = recording.direct(&fixture, &[fast_build.clone(), wide_build.clone()], &v1);
    let screen = direct.screen();
    assert_eq!(
        screen
            .builds
            .cards
            .iter()
            .map(|card| card.id.clone())
            .collect::<Vec<_>>(),
        [
            BuildRef::Official,
            BuildRef::Id("fast".to_owned()),
            BuildRef::Id("wide".to_owned()),
        ]
    );
    let consent = consent_for(&screen, "fast");

    // Only the order of the list changes.
    direct.swap_list(updates(
        &fixture.folders.config,
        &[wide_build, fast_build.clone()],
    ));
    let screen = direct.screen();
    assert_eq!(screen.builds.cards[1].id, BuildRef::Id("wide".to_owned()));
    assert_eq!(screen.builds.cards[2].id, BuildRef::Id("fast".to_owned()));
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let screen = direct.pump("Fast installed after the reorder", |screen| {
        screen
            .builds
            .cards
            .get(2)
            .is_some_and(|card| card.id == BuildRef::Id("fast".to_owned()) && card.installed)
    });
    assert_eq!(screen.builds.cards[1], listed("wide", "Wide"));
    assert_eq!(screen.builds.cards[2], installed("v1"));
    let target = recorded_target(&fixture);
    assert_eq!(
        recording.calls(),
        [
            Recorded::from_entry(&fast_build, None),
            Recorded::from_entry(&fast_build, Some(target.as_path())),
        ]
    );
    assert!(
        fixture
            .data()
            .join(folder("fast"))
            .join("v1/files/bin/run.exe")
            .exists()
    );
    assert!(!fixture.data().join(folder("wide")).exists());
    assert_eq!(fixture.warned(), BTreeSet::from(["fast".to_owned()]));
}

/// A consent taken before only a build's display name changes still installs that build; a
/// changed repository makes the old consent do nothing and a fresh one installs it.
#[test]
fn a_consent_taken_before_a_rename_acts_and_a_changed_source_needs_a_fresh_one() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let recording = Recording::new();
    let fast_build = fast();
    let wide_build = entry("wide", "Wide", &[], &[]);
    let mut direct = recording.direct(&fixture, &[fast_build.clone(), wide_build.clone()], &v1);
    let screen = direct.screen();
    let consent = consent_for(&screen, "fast");
    let wide_consent = consent_for(&screen, "wide");
    let target = recorded_target(&fixture);

    // Only Fast's display name changes.
    let mut renamed = fast_build.clone();
    renamed["name"] = json!("Fast Renamed");
    direct.swap_list(updates(
        &fixture.folders.config,
        &[renamed.clone(), wide_build.clone()],
    ));
    let screen = direct.screen();
    assert_eq!(screen.builds.cards[1].id, BuildRef::Id("fast".to_owned()));
    assert_eq!(screen.builds.cards[1].name, "Fast Renamed");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let screen = direct.pump("the renamed Fast installed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.id == BuildRef::Id("fast".to_owned()) && card.installed)
    });
    assert_eq!(
        screen.builds.cards[1],
        BuildCard {
            name: "Fast Renamed".to_owned(),
            ..installed("v1")
        }
    );
    assert!(!screen.builds.cards[2].installed);
    assert_eq!(
        recording.calls(),
        [
            Recorded::from_entry(&fast_build, None),
            Recorded::from_entry(&fast_build, Some(target.as_path())),
        ]
    );
    assert!(
        fixture
            .data()
            .join(folder("fast"))
            .join("v1/files/bin/run.exe")
            .exists()
    );
    assert!(!fixture.data().join(folder("wide")).exists());
    assert_eq!(fixture.warned(), BTreeSet::from(["fast".to_owned()]));

    // Wide's repository changes under the consent taken before.
    let mut moved = wide_build;
    moved["repository"] = json!("https://forge.example/maker/wide-moved");
    direct.swap_list(updates(&fixture.folders.config, &[renamed, moved.clone()]));
    direct.handle(Event::InstallBuild(
        BuildRef::Id("wide".to_owned()),
        wide_consent,
        true,
    ));
    assert!(direct.worker.shelf.work.is_none());
    let screen = direct.screen();
    assert_eq!(
        recording.calls(),
        [
            Recorded::from_entry(&fast_build, None),
            Recorded::from_entry(&fast_build, Some(target.as_path())),
        ]
    );
    assert!(!screen.builds.cards[2].installed);
    assert_eq!(screen.builds.cards[2].problem, None);
    assert!(!fixture.data().join(folder("wide")).exists());
    assert_eq!(fixture.warned(), BTreeSet::from(["fast".to_owned()]));

    let fresh = consent_for(&screen, "wide");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("wide".to_owned()),
        fresh,
        true,
    ));
    let screen = direct.pump("moved Wide installed", |screen| {
        screen
            .builds
            .cards
            .get(2)
            .is_some_and(|card| card.id == BuildRef::Id("wide".to_owned()) && card.installed)
    });
    assert_eq!(screen.builds.cards[2].version.as_deref(), Some("v1"));
    assert_eq!(
        recording.calls(),
        [
            Recorded::from_entry(&fast_build, None),
            Recorded::from_entry(&fast_build, Some(target.as_path())),
            Recorded::from_entry(&moved, None),
            Recorded::from_entry(&moved, Some(target.as_path())),
        ]
    );
    assert!(
        fixture
            .data()
            .join(folder("wide-moved"))
            .join("v1/files/bin/run.exe")
            .exists()
    );
    assert_eq!(
        fixture.warned(),
        BTreeSet::from(["fast".to_owned(), "wide".to_owned()])
    );
}

/// The warning answered once is remembered for that build alone; another build's install
/// without its own answer does nothing.
#[test]
fn the_warning_is_remembered_for_that_build_alone() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(
            &fixture.folders.config,
            &[fast(), entry("wide", "Wide", &[], &[])],
        ),
        finding(&v1.release, &asked),
        installing(&[&v1]),
    );
    let screen = direct.screen();
    let fast_consent = consent_for(&screen, "fast");
    let wide_consent = consent_for(&screen, "wide");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        fast_consent,
        true,
    ));
    let screen = direct.pump("Fast installed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed)
    });
    assert!(screen.builds.cards[2].ask_first);
    assert_eq!(fixture.warned(), BTreeSet::from(["fast".to_owned()]));
    direct.handle(Event::InstallBuild(
        BuildRef::Id("wide".to_owned()),
        wide_consent.clone(),
        false,
    ));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(direct.worker.shelf.work.is_none());
    assert!(!fixture.data().join(folder("wide")).exists());
    assert_eq!(fixture.warned(), BTreeSet::from(["fast".to_owned()]));
    direct.handle(Event::InstallBuild(
        BuildRef::Id("wide".to_owned()),
        wide_consent,
        true,
    ));
    let screen = direct.pump("Wide installed", |screen| {
        screen
            .builds
            .cards
            .get(2)
            .is_some_and(|card| card.installed)
    });
    assert!(!screen.builds.cards[2].ask_first);
    assert_eq!(
        fixture.warned(),
        BTreeSet::from(["fast".to_owned(), "wide".to_owned()])
    );
    assert!(fixture.data().join(folder("wide")).exists());
}

const RELEASES: &str = "/forge.example/api/v1/repos/maker/fast/releases";

fn looking_on(forge: &Forge, asked: &Arc<AtomicUsize>) -> Arc<LookUp> {
    let (pace, asked) = (forge.pace(), Arc::clone(asked));
    Arc::new(move |build, cancel| {
        asked.fetch_add(1, Ordering::SeqCst);
        engine_builds::Newest::default()
            .look_up_with(&pace, build, cancel)
            .cloned()
    })
}

fn installing_from(forge: &Forge) -> Arc<InstallBuild> {
    let conduct = forge.conduct();
    Arc::new(move |data, build, release, cancel, progress| {
        engine_builds::install_with(&conduct, data.path(), build, release, cancel, progress)
    })
}

// Only the shared dependencies stand in for a finished setup. The chosen build goes through
// the real folder of links and Job::play constructs the plan passed to the start callback.
fn prepare_chosen(
    data: &DataFolder,
    files: &Files,
    _: &Host,
    _: &fetch::Cancel,
    _: &mut dyn FnMut(setup::Event),
) -> Result<Ready, SetupError> {
    let game = data.path().join("game");
    let tools = data.path().join("tools");
    let sdl = tools.join("shared");
    fs::create_dir_all(&sdl).expect("make the controller folder");
    fs::write(sdl.join("SDL3.dll"), "controller").expect("write the shared library");
    fs::create_dir_all(&game).expect("make the writable folder");
    let build = files.build.as_ref().expect("a selected build");
    let larp_exe = setup::prepare_build(data, build, &sdl)?;
    Ok(Ready {
        larp_exe,
        proton: tools.join("proton"),
        umu_run: tools.join("umu-run"),
        umu_folders: game.join("umu"),
        prefix: game.join("prefix"),
        saves: game.join("data"),
        caches: game.join("cache"),
        read_only: vec![tools],
        game,
        tools: Tools::find(data.path())?,
    })
}

fn planned_after_restart(fixture: &Fixture, entry: &Value, expected: &[u8]) {
    let mut settings = fixture.settings();
    assert_eq!(settings.build.as_deref(), Some("fast"));
    settings.sandbox_off = true;
    settings
        .save(&fixture.folders.config)
        .expect("save fixture settings");
    let mut run = Run::start(Parts {
        prepare: prepare_chosen,
        start: |start, desktop, _| {
            let path = start.variables[std::ffi::OsStr::new("SIXSTAR_LARP")]
                .to_str()
                .expect("Unicode executable path")
                .strip_prefix("Z:")
                .expect("Wine drive")
                .replace('\\', "/");
            let exe = Path::new(&path);
            assert!(exe.starts_with(start.data_folder.join("tools/.setup/makers")));
            assert_eq!(
                fs::read(exe.with_file_name("SDL3.dll")).expect("SDL3"),
                b"controller"
            );
            assert_eq!(start.arguments, ["cmd", "/c", "sixstar-start.cmd"]);
            let payload = fs::read(exe).expect("the planned executable");
            fs::write(desktop.host.person_home.join("planned"), payload).expect("record the plan");
            Err(launch::StartError::AlreadyRunning)
        },
        ..parts(
            fixture,
            Some(Maker::Nvidia),
            updates(&fixture.folders.config, std::slice::from_ref(entry)),
            Arc::new(|_, _| panic!("offline start asked the maker")),
            installing(&[]),
        )
    });
    let screen = run.until("selected installation reloaded", |s| {
        s.stage == Stage::Ready && s.builds.cards.get(1).is_some_and(|card| card.installed)
    });
    assert_eq!(screen.builds.chosen, 1);
    assert!(!screen.builds.cards[1].ask_first);
    run.handle(Event::Play);
    run.until("stopped at the planned start", |s| {
        matches!(s.stage, Stage::Failed(_))
    });
    assert_eq!(
        fs::read(fixture.root.path().join("planned")).expect("the captured plan"),
        expected
    );
}

#[test]
fn each_source_change_invalidates_both_the_answer_and_the_open_question() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings.warned_builds.insert("fast".into());
    settings.save(&fixture.folders.config).unwrap();
    let mut original = fast();
    original["tag_prefix"] = json!("v");
    original["archive_name"] = json!("build-{tag}.zip");
    original["archive_parts"] = json!(2);
    let asked = Arc::new(AtomicUsize::new(0));
    let forge = Forge::start();
    let archive = zip_of(&[("bin/run.exe", b"joined")]);
    let (one, two) = archive.split_at(archive.len() / 2);
    let assets = [
        ("build-v1.zip.002", two.len() as u64, forge.address("/two")),
        ("other.zip", 99, forge.address("/other")),
        ("build-v1.zip.001", one.len() as u64, forge.address("/one")),
    ];
    let found = release("v1", false, "2026-12-13T03:38:44Z", &assets);
    forge.put(RELEASES, Response::Body(json!([found]).to_string()));
    forge.put("/one", Response::File(one.to_vec()));
    forge.put("/two", Response::File(two.to_vec()));
    let lists = |value: &Value| updates(&fixture.folders.config, std::slice::from_ref(value));
    let mut direct = Direct::start(
        &fixture,
        None,
        lists(&original),
        looking_on(&forge, &asked),
        installing_from(&forge),
    );
    let id = BuildRef::Id("fast".into());
    let screen = direct.screen();
    assert_eq!(screen.builds.cards[1], listed("fast", "Fast"));
    let token = consent_for(&screen, "fast");
    direct.handle(Event::InstallBuild(id.clone(), token.clone(), false));
    assert!(direct.worker.shelf.work.is_none());
    assert!(fixture.warned().is_empty());
    direct.handle(Event::InstallBuild(id.clone(), token, true));
    direct.pump("confirmed source installed", |s| {
        s.builds.cards[1].installed
    });
    let kept = fixture.settings().warned_sources;
    assert_eq!(
        serde_json::to_value(&kept).unwrap(),
        json!({"fast": {
            "id": "fast", "repository": "https://forge.example/maker/fast",
            "executable": "bin/run.exe", "tag_prefix": "v",
            "archive_name": "build-{tag}.zip", "archive_parts": 2,
        }})
    );
    let mut renamed = original.clone();
    renamed["name"] = json!("Renamed");
    direct.swap_list(lists(&renamed));
    let screen = direct.screen();
    assert!(screen.builds.cards[1].installed);
    assert!(!screen.builds.cards[1].ask_first);
    for (field, value) in [
        ("id", json!("second")),
        ("repository", json!("https://forge.example/new/fast")),
        ("executable", json!("second.exe")),
        ("tag_prefix", json!("v1")),
        ("archive_name", json!("build-v1.zip")),
        ("archive_parts", json!(3)),
    ] {
        direct.swap_list(lists(&original));
        let old = consent_for(&direct.screen(), "fast");
        let mut changed = original.clone();
        changed[field] = value;
        direct.swap_list(lists(&changed));
        direct.handle(Event::InstallBuild(id.clone(), old.clone(), true));
        assert!(direct.worker.shelf.work.is_none(), "{field}");
        let screen = direct.screen();
        let new_id = changed["id"].as_str().unwrap();
        let token = consent_for(&screen, new_id);
        assert_ne!(token, old, "{field}");
        assert_eq!(screen.builds.cards[1], listed(new_id, "Fast"), "{field}");
        let choice = BuildRef::Id(new_id.to_owned());
        direct.handle(Event::ChooseBuild(choice.clone()));
        direct.handle(Event::InstallBuild(choice, token, false));
        assert!(direct.worker.shelf.work.is_none(), "{field}");
        assert_eq!(fixture.settings().build, None);
        assert_eq!(fixture.settings().warned_sources, kept, "{field}");
    }
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(forge.asked(), [RELEASES, "/one", "/two"]);
    direct.swap_list(lists(&renamed));
    direct.handle(Event::ChooseBuild(id));
    drop(direct);
    planned_after_restart(&fixture, &renamed, b"joined");
    assert_eq!(forge.asked(), [RELEASES, "/one", "/two"]);
}

#[test]
fn an_old_check_cannot_supply_files_after_a_selector_or_target_change() {
    for target in [false, true] {
        let fixture = Fixture::new();
        let old = served("v1", 100);
        let script = scripted(0, |_| panic!("unexpected second lookup"));
        let mut direct = Direct::start(
            &fixture,
            None,
            updates(&fixture.folders.config, &[fast()]),
            Arc::clone(&script.look_up),
            installing(&[]),
        );
        direct.handle(Event::CheckBuilds);
        script.started.recv_timeout(WAIT).unwrap();
        if target {
            direct
                .worker
                .change_data_folder(Some(fixture.root.path().join("new")));
        } else {
            let mut changed = fast();
            changed["archive_name"] = json!("other.zip");
            direct.swap_list(updates(&fixture.folders.config, &[changed]));
        }
        assert_eq!(direct.screen().builds.cards[1], listed("fast", "Fast"));
        script.answer.send(Ok(old.release)).unwrap();
        let screen = direct.pump("old answer", |s| !s.builds.checking);
        assert_eq!(screen.builds.cards[1], listed("fast", "Fast"));
        assert_eq!(fixture.warned(), BTreeSet::new());
    }
}

#[test]
fn a_cancel_keeps_only_the_confirmed_source_and_the_previous_files_across_restart() {
    for step in ["question", "lookup", "transfer"] {
        let fixture = Fixture::new();
        let first = served_of("v1", 100, &[("bin/run.exe", b"one")]);
        let second = served_of("v1", 100, &[("bin/run.exe", b"two")]);
        let mut replacement = fast();
        replacement["repository"] = json!("https://forge.example/maker/fast-moved");
        let lists = |entry: &Value| updates(&fixture.folders.config, std::slice::from_ref(entry));
        let id = BuildRef::Id("fast".into());
        let mut direct = Direct::start(
            &fixture,
            None,
            lists(&fast()),
            finding(&first.release, &Arc::default()),
            installing(&[&first]),
        );
        let old = consent_for(&direct.screen(), "fast");
        direct.handle(Event::InstallBuild(id.clone(), old, true));
        direct.pump("A installed", |s| s.builds.cards[1].installed);
        let previous = fixture.settings().warned_sources;
        let before = fixture
            .data()
            .join(folder("fast"))
            .join("v1/files/bin/run.exe");
        let after = fixture
            .data()
            .join(folder("fast-moved"))
            .join("v1/files/bin/run.exe");
        direct.swap_list(lists(&replacement));
        let token = consent_for(&direct.screen(), "fast");
        let source = engine_builds::Source::of(&direct.worker.listed("fast").unwrap());
        if step != "question" {
            let (reached, wait) = mpsc::channel();
            let (resume, gate) = mpsc::channel();
            let gate = Mutex::new(Some(gate));
            if step == "lookup" {
                direct.worker.parts.look_up = Arc::new(move |_, cancel| {
                    let gate = gate.lock().unwrap().take().unwrap();
                    reached.send(()).unwrap();
                    gate.recv_timeout(WAIT).unwrap();
                    assert!(cancel.is_cancelled());
                    Err(LookupError::Cancelled)
                });
            } else {
                direct.worker.parts.look_up = finding(&second.release, &Arc::default());
                let install = installing(&[&second]);
                direct.worker.parts.install_build =
                    Arc::new(move |data, build, release, cancel, report| {
                        install(data, build, release, cancel, &mut |p| {
                            report(p);
                            if p.step == Step::Downloading && p.done > 0 {
                                let gate = gate.lock().unwrap().take();
                                if let Some(gate) = gate {
                                    reached.send(()).unwrap();
                                    gate.recv_timeout(WAIT).unwrap();
                                }
                            }
                        })
                    });
            }
            direct.handle(Event::InstallBuild(id.clone(), token, true));
            wait.recv_timeout(WAIT).unwrap();
            direct.handle(Event::CancelBuild);
            resume.send(()).unwrap();
            direct.wait("confirmed work stopped", |w| w.shelf.work.is_none());
            assert_eq!(fixture.settings().warned_sources.get("fast"), Some(&source));
        } else {
            // Dismissing the question emits no event. An unconfirmed request cannot act either.
            direct.handle(Event::InstallBuild(id.clone(), token, false));
            assert!(direct.worker.shelf.work.is_none());
            assert_eq!(fixture.settings().warned_sources, previous);
        }
        drop(direct);
        let mut reopened = Direct::start(
            &fixture,
            None,
            lists(&replacement),
            finding(&second.release, &Arc::default()),
            installing(&[&second]),
        );
        assert_eq!(fs::read(&before).unwrap(), b"one");
        assert!(!after.exists());
        let screen = reopened.screen();
        assert_eq!(
            screen.builds.cards[1],
            BuildCard {
                ask_first: step == "question",
                ..listed("fast", "Fast")
            }
        );
        let token = consent_for(&screen, "fast");
        reopened.handle(Event::InstallBuild(id.clone(), token.clone(), false));
        if step == "question" {
            assert!(reopened.worker.shelf.work.is_none());
            reopened.handle(Event::InstallBuild(id, token, true));
        }
        reopened.pump("B installed", |s| s.builds.cards[1].installed);
        assert_eq!(fixture.settings().warned_sources.get("fast"), Some(&source));
        assert_eq!(fs::read(after).unwrap(), b"two");
        assert_eq!(fs::read(before).unwrap(), b"one");
        reopened.swap_list(lists(&fast()));
        assert!(reopened.screen().builds.cards[1].ask_first);
    }
}

#[test]
fn the_saved_choice_cannot_override_the_current_system_or_card() {
    let fixture = Fixture::new();
    let restricted = entry("fast", "Fast", &["amd"], &[]);
    let served = served("v1", 100);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Amd),
        updates(&fixture.folders.config, std::slice::from_ref(&restricted)),
        finding(&served.release, &Arc::default()),
        installing(&[&served]),
    );
    let id = BuildRef::Id("fast".into());
    let token = consent_for(&direct.screen(), "fast");
    direct.handle(Event::InstallBuild(id.clone(), token, true));
    direct.pump("installed", |s| s.builds.cards[1].installed);
    direct.handle(Event::ChooseBuild(id));
    let confirmed = fixture.settings();
    assert_eq!(confirmed.build.as_deref(), Some("fast"));
    let mut windows = restricted.clone();
    windows["systems"] = json!(["windows"]);
    let amd = "This build needs an AMD card. Pick another one.";
    let gray = |reason: &str, sentence: &str| BuildCard {
        gray: true,
        reason: reason.to_owned(),
        sentence: sentence.to_owned(),
        version: Some("v1".to_owned()),
        installed: true,
        ..listed("fast", "Fast")
    };
    // Each card is the gray one, marked as the played one: the system's sentence alone when the
    // system does not fit, and her sentence for a card; Play says what keeps it from starting.
    for (entry, maker, expected, refused) in [
        (
            &windows,
            Some(Maker::Amd),
            gray(
                "Made for Windows.",
                "This build is made for Windows. Pick another one.",
            ),
            "Fast is made for Windows. Pick another build.",
        ),
        (
            &restricted,
            Some(Maker::Nvidia),
            gray("Made for AMD cards.", amd),
            "Fast needs an AMD card. Pick another build.",
        ),
        (
            &restricted,
            Some(Maker::Other),
            gray("Made for AMD cards.", amd),
            "Fast needs an AMD card. Pick another build.",
        ),
        (
            &restricted,
            None,
            gray("Made for AMD cards.", amd),
            "Fast needs an AMD card. Pick another build.",
        ),
    ] {
        direct.swap_list(updates(
            &fixture.folders.config,
            std::slice::from_ref(entry),
        ));
        direct.worker.report.as_mut().unwrap().card = maker.map(card);
        direct.worker.look_at_builds();
        let latest = direct.worker.shelf.looks;
        loop {
            let (look, seen) = direct.held_look();
            direct.worker.builds_seen(look, seen);
            if look == latest {
                break;
            }
        }
        let screen = direct.screen();
        assert_eq!(screen.builds.chosen, 1);
        assert_eq!(screen.builds.cards[1], expected);
        assert!(!screen.builds.cards[1].can_start());
        direct.handle(Event::Play);
        assert!(direct.worker.job.is_none());
        // A look still under way keeps the click until it answered.
        let refused = Stage::Failed(refused.to_owned());
        direct.wait("Play refused", |worker| worker.screen.stage == refused);
        assert_eq!(fixture.prepared(), None);
        assert_eq!(fixture.settings().build, confirmed.build);
        assert_eq!(fixture.settings().warned_sources, confirmed.warned_sources);
        assert!(fixture.settings().tried_sources.is_empty());
    }
    direct.handle(Event::ChooseBuild(BuildRef::Official));
    assert_eq!(fixture.settings().build, None);
    assert_eq!(direct.screen().builds.chosen, 0);
}

/// The system check asks again when the window comes to the front, and its newest answer decides:
/// a card it no longer names, or another maker's, turns the restricted choice's card gray and
/// takes its start away until the card is back.
#[test]
fn a_new_check_without_the_allowed_card_refuses_the_saved_choice_until_the_card_is_back() {
    for next in [None, Some(Maker::Nvidia)] {
        let fixture = Fixture::new();
        let restricted = entry("fast", "Fast", &["amd"], &[]);
        let served = served("v1", 100);
        let maker = Arc::new(Mutex::new(Some(Maker::Amd)));
        let mut parts = parts(
            &fixture,
            None,
            updates(&fixture.folders.config, &[restricted]),
            finding(&served.release, &Arc::default()),
            installing(&[&served]),
        );
        let (asked, rest) = (Arc::clone(&maker), Arc::clone(&parts.check));
        parts.check = Arc::new(move |needs: &Needs| Report {
            card: asked.lock().unwrap().map(card),
            ..rest(needs)
        });
        let mut run = Run::start(parts);
        install_fast(&mut run, "v1");
        run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
        run.until("Fast chosen", |screen| screen.builds.chosen == 1);

        *maker.lock().unwrap() = next;
        run.launcher.came_to_front();
        let screen = run.until("the choice is not offered", |screen| {
            screen.builds.cards.get(1).is_some_and(|card| card.gray)
        });
        assert_eq!(screen.builds.chosen, 1);
        assert_eq!(screen.builds.cards[1].source, BuildSource::Maker);
        assert_eq!(screen.builds.cards[1].reason, "Made for AMD cards.");
        assert_eq!(
            screen.builds.cards[1].sentence,
            "This build needs an AMD card. Pick another one."
        );
        assert!(!screen.builds.cards[1].can_start());
        run.handle(Event::Play);
        run.until("Play refused", |screen| {
            matches!(screen.stage, Stage::Failed(_))
        });
        assert_eq!(fixture.prepared(), None);
        assert_eq!(fixture.settings().build.as_deref(), Some("fast"));

        *maker.lock().unwrap() = Some(Maker::Amd);
        run.launcher.came_to_front();
        run.until("offered and installed again", |screen| {
            screen.builds.cards.get(1) == Some(&installed("v1"))
        });
    }
}

/// Before the first check has ended the chosen build keeps its card with name and line, without a
/// reason, a sentence or a button; the check decides what the card says.
#[test]
fn the_chosen_build_reports_no_problem_before_the_first_check_answers() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings.build = Some("fast".to_owned());
    settings.save(&fixture.folders.config).unwrap();
    let restricted = entry("fast", "Fast", &["amd"], &[]);
    let mut elsewhere = restricted.clone();
    elsewhere["systems"] = json!(["windows"]);
    let mut direct = Direct::start(
        &fixture,
        None,
        updates(&fixture.folders.config, std::slice::from_ref(&restricted)),
        Arc::new(|_, _| panic!("a host was asked")),
        installing(&[]),
    );
    let gray = |reason: &str, sentence: &str| BuildCard {
        gray: true,
        reason: reason.to_owned(),
        sentence: sentence.to_owned(),
        ..listed("fast", "Fast")
    };
    let refused = gray(
        "Made for AMD cards.",
        "This build needs an AMD card. Pick another one.",
    );
    assert_eq!(direct.screen().builds.cards[1], refused);
    let answered = direct.worker.report.take();
    let screen = direct.screen();
    assert_eq!(screen.stage, Stage::Checking);
    assert_eq!(screen.builds.chosen, 1);
    assert_eq!(
        screen.builds.cards[1],
        BuildCard {
            gray: true,
            ..listed("fast", "Fast")
        }
    );
    // A build made for another system is gray at once, by its systems alone.
    direct.swap_list(updates(&fixture.folders.config, &[elsewhere]));
    assert_eq!(
        direct.screen().builds.cards[1],
        gray(
            "Made for Windows.",
            "This build is made for Windows. Pick another one."
        )
    );
    direct.swap_list(updates(&fixture.folders.config, &[restricted]));
    direct.worker.report = answered;
    assert_eq!(direct.screen().builds.cards[1], refused);
}

/// The chosen build's gray card and the line beside Play say what keeps the build from this
/// computer, the system's sentence first and alone when both do not fit; a build the list no
/// longer names keeps today's card and sentence.
#[test]
fn a_chosen_build_for_other_cards_says_which_and_a_delisted_one_that_it_is_gone() {
    let only = |makers: &[&str]| entry("fast", "Fast", makers, &[]);
    let mut elsewhere = only(&["amd"]);
    elsewhere["systems"] = json!(["windows"]);
    let amd = "This build needs an AMD card. Pick another one.";
    let gone = "This build is no longer offered. Pick another one.";
    for (listed, maker, reason, sentence, said) in [
        (
            only(&["amd"]),
            Some(Maker::Nvidia),
            "Made for AMD cards.",
            amd,
            "Fast needs an AMD card. Pick another build.",
        ),
        (
            only(&["amd"]),
            Some(Maker::Other),
            "Made for AMD cards.",
            amd,
            "Fast needs an AMD card. Pick another build.",
        ),
        (
            only(&["amd"]),
            None,
            "Made for AMD cards.",
            amd,
            "Fast needs an AMD card. Pick another build.",
        ),
        (
            only(&["amd", "intel"]),
            Some(Maker::Nvidia),
            "Made for AMD and Intel cards.",
            "This build needs an AMD or Intel card. Pick another one.",
            "Fast needs an AMD or Intel card. Pick another build.",
        ),
        (
            only(&["nvidia", "intel", "apple"]),
            Some(Maker::Amd),
            "Made for NVIDIA, Intel and Apple cards.",
            "This build needs an NVIDIA, Intel or Apple card. Pick another one.",
            "Fast needs an NVIDIA, Intel or Apple card. Pick another build.",
        ),
        (
            entry("fast", "Fast", &[], &["intel", "nvidia"]),
            Some(Maker::Nvidia),
            "Not made for NVIDIA cards.",
            "This build isn't for NVIDIA cards. Pick another one.",
            "Fast isn't for NVIDIA cards. Pick another build.",
        ),
        (
            elsewhere,
            Some(Maker::Nvidia),
            "Made for Windows. Made for AMD cards.",
            "This build is made for Windows. Pick another one.",
            "Fast is made for Windows. Pick another build.",
        ),
    ] {
        let fixture = Fixture::new();
        let mut settings = fixture.settings();
        settings.build = Some("fast".to_owned());
        settings.save(&fixture.folders.config).unwrap();
        let case = format!("{listed} on {maker:?}");
        let mut direct = Direct::start(
            &fixture,
            maker,
            updates(&fixture.folders.config, &[listed]),
            Arc::new(|_, _| panic!("a host was asked")),
            installing(&[]),
        );
        let builds = direct.screen().builds;
        let card = &builds.cards[builds.chosen];
        assert_eq!(card.id, BuildRef::Id("fast".to_owned()), "{case}");
        assert_eq!(card.name, "Fast", "{case}");
        assert!(card.gray, "{case}");
        assert!(!card.can_start(), "{case}");
        assert_eq!(card.reason, reason, "{case}");
        assert_eq!(card.sentence, sentence, "{case}");
        direct.handle(Event::Play);
        let Stage::Failed(line) = direct.screen().stage else {
            panic!("{case}: Play was not refused");
        };
        assert_eq!(line, said, "{case}");
        assert_eq!(fixture.prepared(), None, "{case}");
        assert_eq!(fixture.settings().build.as_deref(), Some("fast"), "{case}");
    }

    // A chosen build the list no longer names keeps today's card and sentence, without TRY
    // ANYWAY.
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings.build = Some("fast".to_owned());
    settings.save(&fixture.folders.config).unwrap();
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(
            &fixture.folders.config,
            &[entry("other", "Other", &[], &[])],
        ),
        Arc::new(|_, _| panic!("a host was asked")),
        installing(&[]),
    );
    let builds = direct.screen().builds;
    assert_eq!(
        builds.chosen, 2,
        "the official card, Other's and the chosen one's"
    );
    let card = &builds.cards[2];
    assert_eq!(card.id, BuildRef::Id("fast".to_owned()));
    assert_eq!(card.source, BuildSource::Unlisted);
    assert_eq!(card.problem.as_deref(), Some(gone));
    assert!(!card.gray);
    assert!(!card.can_start());
    direct.handle(Event::Play);
    assert_eq!(
        direct.screen().stage,
        Stage::Failed("fast is no longer offered. Pick another build.".to_owned())
    );

    // A chosen build the list names and offers has the sentence of an uninstalled one.
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings.build = Some("other".to_owned());
    settings.save(&fixture.folders.config).unwrap();
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(
            &fixture.folders.config,
            &[entry("other", "Other", &[], &[])],
        ),
        Arc::new(|_, _| panic!("a host was asked")),
        installing(&[]),
    );
    let builds = direct.screen().builds;
    let card = &builds.cards[builds.chosen];
    assert_eq!(card.id, BuildRef::Id("other".to_owned()));
    assert_eq!(card.source, BuildSource::Maker);
    assert!(!card.gray);
    assert_eq!(card.reason, "");
    assert_eq!(card.sentence, "");
    assert!(!card.can_start());
    direct.handle(Event::Play);
    assert_eq!(
        direct.screen().stage,
        Stage::Failed(
            "Other isn't installed. Install it on the Builds page, or pick another build."
                .to_owned()
        )
    );
}

/// A build installed and chosen while it fit turns gray when a new list narrows it to cards this
/// computer lacks: the card is the gray one, marked as the played one, with her sentence; Play is
/// refused and starts nothing; the try yes downloads nothing, asks no host and lets Play prepare
/// its files; a later removal keeps the yes and turns the card gray again with its reason.
#[test]
fn a_narrowed_chosen_build_turns_gray_and_a_try_yes_lets_it_play() {
    let fixture = Fixture::new();
    let (v1, v2) = (served("v1", 100), served("v2", 200));
    let mut narrowed = fast();
    narrowed["makers"] = json!(["intel"]);
    let lists = |entry: &Value| updates(&fixture.folders.config, std::slice::from_ref(entry));
    let asked = Arc::new(AtomicUsize::new(0));
    // Its maker has v1 when it is installed, and v2 ever after.
    let look_up: Arc<LookUp> = {
        let asked = Arc::clone(&asked);
        let (first, later) = (v1.release.clone(), v2.release.clone());
        Arc::new(move |build: &Build, _: &fetch::Cancel| {
            let release = if asked.fetch_add(1, Ordering::SeqCst) == 0 {
                &first
            } else {
                &later
            };
            Ok(Release {
                source: engine_builds::Source::of(build).key(),
                ..release.clone()
            })
        })
    };
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        lists(&fast()),
        look_up,
        installing(&[&v1]),
    );
    let id = BuildRef::Id("fast".into());
    let consent = consent_for(&direct.screen(), "fast");
    direct.handle(Event::InstallBuild(id.clone(), consent, true));
    direct.pump("Fast installed", |s| s.builds.cards[1].installed);
    direct.handle(Event::ChooseBuild(id.clone()));
    assert_eq!(fixture.settings().build.as_deref(), Some("fast"));
    // Its maker is asked while it fits, and its card offers the newer release.
    direct.handle(Event::CheckBuilds);
    let screen = direct.pump("the check answered", |s| !s.builds.checking);
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(
        screen.builds.cards[1].offer,
        Some(BuildOffer {
            version: "v2".into(),
            size: v2.release.size,
            repair: false,
            changed: false,
        })
    );

    // The new list keeps Fast for Intel cards alone: no try yes yet.
    direct.swap_list(lists(&narrowed));
    let screen = direct.screen();
    assert_eq!(screen.builds.chosen, 1);
    assert_eq!(
        screen.builds.cards[1],
        BuildCard {
            gray: true,
            reason: "Made for Intel cards.".to_owned(),
            sentence: "This build needs an Intel card. Pick another one.".to_owned(),
            version: Some("v1".to_owned()),
            installed: true,
            ..listed("fast", "Fast")
        }
    );
    assert!(!screen.builds.cards[1].can_start());
    // No host is asked of a gray build, and its card names no size or newer version.
    direct.handle(Event::CheckBuilds);
    direct.pump("the gray check ended", |s| !s.builds.checking);
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(direct.screen().builds.cards[1].offer, None);
    // Without the try yes Play is refused, starts nothing, and keeps the choice.
    direct.handle(Event::Play);
    assert!(direct.worker.job.is_none());
    assert_eq!(
        direct.screen().stage,
        Stage::Failed("Fast needs an Intel card. Pick another build.".to_owned())
    );
    assert_eq!(fixture.prepared(), None);
    assert_eq!(fixture.settings().build.as_deref(), Some("fast"));
    assert!(fixture.settings().tried_sources.is_empty());

    // The try yes keeps the source, downloads nothing and asks no host: the card is an ordinary
    // one again, keeping its reason and its offer.
    let consent = consent_for(&direct.screen(), "fast");
    direct.handle(Event::TryBuild(id.clone(), consent));
    let screen = direct.screen();
    assert!(direct.worker.shelf.work.is_none(), "the try yes downloaded");
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    assert_eq!(
        screen.builds.cards[1],
        BuildCard {
            reason: "Made for Intel cards.".to_owned(),
            offer: Some(BuildOffer {
                version: "v2".into(),
                size: v2.release.size,
                repair: false,
                changed: false,
            }),
            version: Some("v1".to_owned()),
            installed: true,
            ask_first: false,
            ..listed("fast", "Fast")
        }
    );
    assert!(screen.builds.cards[1].can_start());
    assert_eq!(
        screen.stage,
        Stage::Ready,
        "the refusal beside Play goes once the build can start"
    );
    assert_eq!(
        fixture.settings().tried_sources.get("fast"),
        fixture.settings().warned_sources.get("fast")
    );
    assert!(fixture.settings().tried_sources.contains_key("fast"));

    // Play prepares its files.
    direct.handle(Event::Play);
    direct.wait("Play noted the plan", |worker| {
        worker.job.is_none() && matches!(worker.screen.stage, Stage::Failed(_))
    });
    assert_eq!(fixture.prepared().as_deref(), Some("Some(\"fast v1\")"));

    // A removal keeps the yes: the card is gray again, keeps her sentence and asks no question.
    let consent = consent_for(&direct.screen(), "fast");
    direct.handle(Event::RemoveBuild(id, consent));
    let screen = direct.pump("Fast removed", |s| {
        s.builds.cards.get(1).is_some_and(|card| !card.installed)
    });
    assert!(screen.builds.cards[1].gray);
    assert_eq!(screen.builds.cards[1].reason, "Made for Intel cards.");
    assert_eq!(
        screen.builds.cards[1].sentence,
        "This build needs an Intel card. Pick another one."
    );
    assert!(!screen.builds.cards[1].ask_first);
    assert!(fixture.settings().tried_sources.contains_key("fast"));
    assert!(!fixture.data().join(folder("fast")).exists());
}

/// The try yes belongs to the source: another repository under the same id turns the card gray
/// again, asks again, and Play starts nothing of the old files.
#[test]
fn the_try_yes_belongs_to_the_source() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut narrowed = fast();
    narrowed["makers"] = json!(["intel"]);
    let mut moved = narrowed.clone();
    moved["repository"] = json!("https://forge.example/maker/fast-moved");
    let lists = |entry: &Value| updates(&fixture.folders.config, std::slice::from_ref(entry));
    let asked = Arc::new(AtomicUsize::new(0));
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        lists(&narrowed),
        finding(&v1.release, &asked),
        installing(&[&v1]),
    );
    let id = BuildRef::Id("fast".into());
    let screen = direct.screen();
    assert!(screen.builds.cards[1].gray);
    assert!(screen.builds.cards[1].ask_first);
    let consent = consent_for(&screen, "fast");
    let old = engine_builds::Source::of(&direct.worker.listed("fast").unwrap());
    direct.handle(Event::TryBuild(id.clone(), consent));
    let installed = direct.pump("Fast installed after the try yes", |s| {
        s.builds.cards[1].installed && !s.builds.cards[1].gray
    });
    assert_eq!(installed.builds.cards[1].reason, "Made for Intel cards.");
    assert_eq!(fixture.settings().tried_sources.get("fast"), Some(&old));
    assert_eq!(fixture.settings().warned_sources.get("fast"), Some(&old));
    direct.handle(Event::ChooseBuild(id));
    assert_eq!(fixture.settings().build.as_deref(), Some("fast"));

    direct.swap_list(lists(&moved));
    let screen = direct.screen();
    assert!(screen.builds.cards[1].gray);
    assert!(screen.builds.cards[1].ask_first);
    assert_eq!(
        screen.builds.cards[1].sentence,
        "This build needs an Intel card. Pick another one."
    );
    assert!(!screen.builds.cards[1].installed);
    direct.handle(Event::Play);
    assert!(direct.worker.job.is_none());
    assert_eq!(
        direct.screen().stage,
        Stage::Failed("Fast needs an Intel card. Pick another build.".to_owned())
    );
    assert_eq!(fixture.prepared(), None);
}

/// A question belongs to the card it was asked from: when the build stops or starts to fit while
/// the install question or the try question is open, its answer changes nothing and downloads
/// nothing.
#[test]
fn a_question_changes_nothing_when_the_build_stops_or_starts_to_fit() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let mut narrowed = fast();
    narrowed["makers"] = json!(["intel"]);
    let lists = |entry: &Value| updates(&fixture.folders.config, std::slice::from_ref(entry));
    let id = BuildRef::Id("fast".into());

    // The install question was asked while Fast fit, and a new list narrowed it meanwhile.
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        lists(&fast()),
        finding(&v1.release, &asked),
        installing(&[&v1]),
    );
    let consent = consent_for(&direct.screen(), "fast");
    direct.swap_list(lists(&narrowed));
    direct.handle(Event::InstallBuild(id.clone(), consent, true));
    assert!(direct.worker.shelf.work.is_none());
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert!(fixture.settings().warned_sources.is_empty());
    assert!(fixture.settings().tried_sources.is_empty());
    assert!(!fixture.data().join(folder("fast")).exists());

    // The try question was asked while Fast did not fit, and a new list offers it here meanwhile.
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        lists(&narrowed),
        finding(&v1.release, &asked),
        installing(&[&v1]),
    );
    let consent = consent_for(&direct.screen(), "fast");
    assert!(direct.screen().builds.cards[1].ask_first);
    direct.swap_list(lists(&fast()));
    direct.handle(Event::TryBuild(id, consent));
    assert!(direct.worker.shelf.work.is_none());
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert!(fixture.settings().warned_sources.is_empty());
    assert!(fixture.settings().tried_sources.is_empty());
    assert!(!fixture.data().join(folder("fast")).exists());
}

/// A cancelled install after the try yes keeps the promise: the card stays gray with the reason,
/// its button starts the install without asking again, and the host is asked once.
#[test]
fn a_cancelled_try_install_keeps_the_yes_and_its_button_starts_it_again() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let mut narrowed = fast();
    narrowed["makers"] = json!(["intel"]);
    let lists = |entry: &Value| updates(&fixture.folders.config, std::slice::from_ref(entry));
    let real = installing(&[&v1]);
    let first = Arc::new(AtomicBool::new(true));
    let flaky: Arc<InstallBuild> = {
        let first = Arc::clone(&first);
        Arc::new(
            move |data: &DataFolder,
                  build: &Build,
                  release: &Release,
                  cancel: &fetch::Cancel,
                  progress: &mut dyn FnMut(Fetched)|
                  -> Result<engine_builds::Installed, InstallError> {
                if first.swap(false, Ordering::SeqCst) {
                    return Err(InstallError::Cancelled);
                }
                real(data, build, release, cancel, progress)
            },
        )
    };
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        lists(&narrowed),
        finding(&v1.release, &asked),
        flaky,
    );
    let id = BuildRef::Id("fast".into());
    let consent = consent_for(&direct.screen(), "fast");
    direct.handle(Event::TryBuild(id.clone(), consent));
    let screen = direct.pump("the cancelled install", |s| {
        s.builds.cards[1].work.is_none() && !s.builds.cards[1].ask_first
    });
    assert!(screen.builds.cards[1].gray);
    assert_eq!(screen.builds.cards[1].reason, "Made for Intel cards.");
    assert_eq!(
        fixture.settings().tried_sources.get("fast"),
        fixture.settings().warned_sources.get("fast")
    );
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(!fixture.data().join(folder("fast")).exists());
    // The button starts the install without asking: the yes is kept, the host is not asked again.
    let consent = consent_for(&screen, "fast");
    direct.handle(Event::InstallBuild(id, consent, false));
    let screen = direct.pump("installed by the kept yes", |s| {
        s.builds.cards[1].installed && !s.builds.cards[1].gray
    });
    assert_eq!(screen.builds.cards[1].reason, "Made for Intel cards.");
    assert!(!screen.builds.cards[1].ask_first);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(fixture.data().join(folder("fast")).exists());
}

/// A check that found no card leaves the card out of a request, though an earlier check named
/// one: the last card ever found is not kept for the request.
#[test]
fn a_request_after_a_check_that_found_no_card_leaves_the_card_out() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    );
    let addresses: Arc<Mutex<Vec<String>>> = Arc::default();
    let opened = Arc::clone(&addresses);
    direct.worker.parts.ask_site = Arc::new(|| Some(200));
    direct.worker.parts.open_browser = Arc::new(move |address: &str| {
        opened
            .lock()
            .expect("the addresses")
            .push(address.to_owned());
        Ok(())
    });
    direct.handle(Event::RequestBuild);
    direct.wait("the request with the card", |worker| {
        !worker.screen.request.asking && addresses.lock().expect("the addresses").len() == 1
    });
    let first = addresses.lock().expect("the addresses")[0].clone();
    assert!(first.contains("&card=A%20graphics%20card"), "{first}");

    // The next check finds no card: the window still remembers the last one for Play.
    direct.worker.checked_maker = Some(crate::engine::list::CardMaker::Nvidia);
    direct.worker.checked(
        Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        },
        None,
    );
    assert_eq!(direct.worker.known_card, Some(card(Maker::Nvidia)));
    direct.handle(Event::RequestBuild);
    direct.wait("the request without a card", |worker| {
        !worker.screen.request.asking && addresses.lock().expect("the addresses").len() == 2
    });
    let second = addresses.lock().expect("the addresses")[1].clone();
    assert!(
        !second.contains("card="),
        "a card the last check found none of is named: {second}"
    );
}

/// A "Soon" entry shows at the end as a gray card nothing can be asked, downloaded, chosen or
/// kept for; a build of the same id that this launcher took hides it, while one it left out
/// hides nothing.
#[test]
fn a_soon_entry_shows_unless_a_build_of_its_id_was_taken() {
    let soon = [json!({ "id": "victory", "name": "VIctory" })];
    let fixture = Fixture::new();
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates_with_soon(&fixture.folders.config, &[], &soon),
        Arc::new(|_, _| panic!("a host was asked")),
        installing(&[]),
    );
    let screen = direct.screen();
    assert_eq!(screen.builds.cards.len(), 2);
    let card = &screen.builds.cards[1];
    assert_eq!(card.id, BuildRef::Id("victory".to_owned()));
    assert_eq!(card.name, "VIctory");
    assert_eq!(card.source, BuildSource::Soon);
    assert!(card.gray);
    assert!(!card.can_start());
    assert_eq!(
        (
            card.offer.is_some(),
            card.work.is_some(),
            card.problem.is_some()
        ),
        (false, false, false)
    );
    let id = BuildRef::Id("victory".to_owned());
    let consent = consent_for(&screen, "victory");
    direct.handle(Event::ChooseBuild(id.clone()));
    direct.handle(Event::InstallBuild(id.clone(), consent.clone(), true));
    direct.handle(Event::TryBuild(id, consent));
    assert!(direct.worker.shelf.work.is_none());
    assert_eq!(fixture.settings().build, None);
    assert!(fixture.settings().warned_sources.is_empty());
    assert!(fixture.settings().tried_sources.is_empty());

    // A build of that id this launcher took: only the build shows.
    let fixture = Fixture::new();
    let taken = entry("victory", "VIctory", &[], &[]);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates_with_soon(&fixture.folders.config, &[taken], &soon),
        finding(&served("v1", 100).release, &Arc::default()),
        installing(&[]),
    );
    let screen = direct.screen();
    assert_eq!(screen.builds.cards.len(), 2);
    assert_eq!(screen.builds.cards[1].source, BuildSource::Maker);

    // A build of that id left out for a field this launcher does not know hides nothing.
    let fixture = Fixture::new();
    let mut unknown = entry("victory", "VIctory", &[], &[]);
    unknown["zz_new"] = json!(1);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates_with_soon(&fixture.folders.config, &[unknown], &soon),
        Arc::new(|_, _| panic!("a host was asked")),
        installing(&[]),
    );
    let screen = direct.screen();
    assert_eq!(screen.builds.cards.len(), 2);
    assert_eq!(screen.builds.cards[1].source, BuildSource::Soon);
}

/// A chosen build the list no longer names keeps the name it was installed under, says that it gets
/// no more updates and goes on playing, chosen or chosen again; the card's REMOVE works.
#[test]
fn a_chosen_build_the_list_no_longer_names_keeps_the_name_it_was_installed_under() {
    let fixture = Fixture::new();
    let served = served("v1", 100);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, std::slice::from_ref(&fast())),
        finding(&served.release, &Arc::default()),
        installing(&[&served]),
    );
    let id = BuildRef::Id("fast".into());
    let token = consent_for(&direct.screen(), "fast");
    direct.handle(Event::InstallBuild(id.clone(), token, true));
    direct.pump("installed", |s| s.builds.cards[1].installed);
    direct.handle(Event::ChooseBuild(id));
    direct.swap_list(updates(&fixture.folders.config, &[]));
    direct.worker.look_at_builds();
    let latest = direct.worker.shelf.looks;
    loop {
        let (look, seen) = direct.held_look();
        direct.worker.builds_seen(look, seen);
        if look == latest {
            break;
        }
    }
    let screen = direct.screen();
    assert_eq!(screen.builds.chosen, 1);
    let gone_from_the_list = BuildCard {
        id: BuildRef::Id("fast".into()),
        name: "Fast".to_owned(),
        line: String::new(),
        source: BuildSource::Maker,
        version: Some("v1".to_owned()),
        installed: true,
        offer: None,
        ask_first: false,
        work: None,
        problem: None,
        gray: false,
        reason: screen.builds.cards[1].reason.clone(),
        sentence: String::new(),
    };
    assert!(!gone_from_the_list.reason.is_empty(), "it says so");
    assert_eq!(screen.builds.cards[1], gone_from_the_list);
    assert!(screen.builds.cards[1].can_start());
    let started = played(&mut direct, &fixture);
    assert_eq!(started.as_deref(), Some("Some(\"fast v1\")"));
    // Its card stands there while the official larp is chosen, and it can be chosen again.
    direct.handle(Event::ChooseBuild(BuildRef::Official));
    let screen = direct.screen();
    assert_eq!(screen.builds.chosen, 0);
    assert_eq!(screen.builds.cards[1], gone_from_the_list);
    direct.handle(Event::ChooseBuild(BuildRef::Id("fast".into())));
    let screen = direct.screen();
    assert_eq!(screen.builds.chosen, 1);
    // The card's REMOVE works: the installation it shows goes.
    direct.handle(Event::RemoveBuild(
        BuildRef::Id("fast".into()),
        consent_for(&screen, "fast"),
    ));
    let removed = direct.pump("removed", |s| !s.builds.cards[1].installed);
    assert_eq!(removed.builds.cards[1].source, BuildSource::Unlisted);
    let stage = direct.screen().stage;
    assert!(matches!(stage, Stage::Failed(_)), "{stage:?}");
    assert!(!fixture.data().join(folder("fast")).exists());
}

/// An installation record an older launcher wrote has no name; the last run's recorded name
/// stands in, and the card still shows the build installed rather than "Not installed".
#[test]
fn an_old_install_record_without_a_name_keeps_the_name_the_last_run_recorded() {
    let fixture = Fixture::new();
    let served = served("v1", 100);
    let mut first = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, std::slice::from_ref(&fast())),
        finding(&served.release, &Arc::default()),
        installing(&[&served]),
    );
    let id = BuildRef::Id("fast".into());
    let token = consent_for(&first.screen(), "fast");
    first.handle(Event::InstallBuild(id.clone(), token, true));
    first.pump("installed", |s| s.builds.cards[1].installed);
    first.handle(Event::ChooseBuild(id));
    drop(first);

    // The record as an older launcher wrote it, and the run history that names the build.
    let record = fixture.data().join(folder("fast")).join(".installed.json");
    let mut value: Value =
        serde_json::from_slice(&fs::read(&record).expect("the record")).expect("its JSON");
    value.as_object_mut().expect("a JSON object").remove("name");
    fs::write(&record, value.to_string()).expect("write the old record");
    let logs = fixture.data().join("logs");
    fs::create_dir_all(&logs).expect("make the logs folder");
    fs::write(
        logs.join("sixstar-history.json"),
        json!({
            "version": 1,
            "total": 10,
            "runs": [{
                "started": 1,
                "length": 10,
                "ending": "stopped",
                "build": {"id": "fast", "name": "Fast", "version": "v1"},
            }],
        })
        .to_string(),
    )
    .expect("write the run history");

    let mut reopened = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[]),
        finding(&served.release, &Arc::default()),
        installing(&[]),
    );
    let screen = reopened.screen();
    assert_eq!(screen.builds.chosen, 1);
    assert_eq!(screen.builds.cards[1].name, "Fast");
    assert_eq!(screen.builds.cards[1].version.as_deref(), Some("v1"));
    assert!(screen.builds.cards[1].installed);
    assert!(screen.builds.cards[1].can_start());
}

#[test]
fn a_successful_late_transfer_cannot_supply_the_new_source_after_a_restart() {
    let fixture = Fixture::new();
    let a = fast();
    let mut b = a.clone();
    b["repository"] = json!("https://forge.example/maker/fast-moved");
    let lists = |entry: &Value| updates(&fixture.folders.config, std::slice::from_ref(entry));
    let first = served_of("v1", 100, &[("bin/run.exe", b"one")]);
    let second = served_of("v1", 100, &[("bin/run.exe", b"two")]);
    assert_eq!(first.release.size, second.release.size);
    let (pause, held) = mpsc::channel();
    let (resume, gate) = mpsc::channel();
    let gate = Mutex::new(Some(gate));
    let install = installing(&[&first]);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        lists(&a),
        finding(&first.release, &Arc::default()),
        Arc::new(move |data, build, release, cancel, progress| {
            install(data, build, release, cancel, &mut |p| {
                progress(p);
                if p.step == Step::Downloading
                    && p.done > 0
                    && let Some(gate) = gate.lock().unwrap().take()
                {
                    pause.send(()).unwrap();
                    gate.recv_timeout(WAIT).unwrap();
                }
            })
        }),
    );
    let id = BuildRef::Id("fast".into());
    let stale = consent_for(&direct.screen(), "fast");
    direct.handle(Event::InstallBuild(id.clone(), stale, true));
    held.recv_timeout(WAIT).unwrap();
    let old = fixture
        .data()
        .join(folder("fast"))
        .join("v1/files/bin/run.exe");
    let new = fixture.data().join(folder("fast-moved"));
    let original = fixture.settings().warned_sources;
    direct.swap_list(lists(&b));
    let hidden = direct.screen();
    assert!(hidden.builds.hidden_work.is_some());
    assert_eq!(hidden.builds.cards[1], listed("fast", "Fast"));
    assert!(!new.exists());
    resume.send(()).unwrap();
    let after = direct.wait("the old operation completed", |w| w.shelf.work.is_none());
    assert_eq!(after.builds.cards[1], listed("fast", "Fast"));
    assert_eq!(fs::read(&old).unwrap(), b"one");
    assert!(!new.exists());
    assert_eq!(fixture.settings().warned_sources, original);
    let (look, seen) = direct.held_look();
    direct.worker.builds_seen(look, seen);
    assert_eq!(direct.screen().builds.cards[1], listed("fast", "Fast"));
    drop(direct);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        lists(&b),
        finding(&second.release, &Arc::default()),
        installing(&[&second]),
    );
    let after = direct.screen();
    assert_eq!(after.builds.cards[1], listed("fast", "Fast"));
    let token = consent_for(&after, "fast");
    direct.handle(Event::ChooseBuild(id.clone()));
    direct.handle(Event::RemoveBuild(id.clone(), token.clone()));
    direct.handle(Event::InstallBuild(id.clone(), token.clone(), false));
    assert!(direct.worker.shelf.work.is_none());
    assert_eq!(fixture.settings().build, None);
    assert_eq!(fixture.settings().warned_sources, original);
    assert!(!new.exists());
    direct.handle(Event::InstallBuild(id.clone(), token, true));
    let done = direct.pump("the replacement source", |s| s.builds.cards[1].installed);
    assert_eq!(done.builds.cards[1], installed("v1"));
    assert_ne!(fixture.settings().warned_sources, original);
    assert_eq!(fs::read(&old).unwrap(), b"one");
    assert_eq!(fs::read(new.join("v1/files/bin/run.exe")).unwrap(), b"two");
    direct.handle(Event::ChooseBuild(id.clone()));
    drop(direct);
    planned_after_restart(&fixture, &b, b"two");
    let mut direct = Direct::start(
        &fixture,
        None,
        lists(&b),
        finding(&second.release, &Arc::default()),
        installing(&[]),
    );
    let token = consent_for(&direct.screen(), "fast");
    direct.handle(Event::RemoveBuild(id, token));
    direct.wait("B removed", |w| w.shelf.work.is_none());
    assert!(!new.exists());
    assert_eq!(fs::read(old).unwrap(), b"one");
}

#[test]
fn a_refused_newest_release_withdraws_both_install_and_update_until_a_valid_lookup() {
    for existing in [false, true] {
        let fixture = Fixture::new();
        let forge = Forge::start();
        let entry = fast();
        let older = zip_of(&[("bin/run.exe", b"old")]);
        let candidate = zip_of(&[("bin/run.exe", b"candidate")]);
        let newer = zip_of(&[("bin/run.exe", b"latest")]);
        let put = |tag: &str, fraction: &str, path: &str, bytes: &[u8]| {
            forge.put(path, Response::File(bytes.to_vec()));
            release(
                tag,
                false,
                &format!("2026-12-13T03:38:44.{fraction}Z"),
                &[("engine.zip", bytes.len() as u64, forge.address(path))],
            )
        };
        let v0 = put("v0", "10", "/old", &older);
        let v1 = put("v1", "11", "/candidate", &candidate);
        let v2 = put("v2", "12", "/latest", &newer);
        let make = || {
            Direct::start(
                &fixture,
                None,
                updates(&fixture.folders.config, std::slice::from_ref(&entry)),
                looking_on(&forge, &Arc::default()),
                installing_from(&forge),
            )
        };
        let id = BuildRef::Id("fast".into());
        if existing {
            forge.put(RELEASES, Response::Body(json!([v0]).to_string()));
            let mut direct = make();
            let token = consent_for(&direct.screen(), "fast");
            direct.handle(Event::InstallBuild(id.clone(), token, true));
            direct.pump("the older installation", |s| s.builds.cards[1].installed);
            direct.handle(Event::ChooseBuild(id.clone()));
        }
        let mut direct = make();
        let mut duplicate = v2.clone();
        duplicate["assets"] = json!([v2["assets"][0], v2["assets"][0]]);
        let mut missing = v2.clone();
        missing["assets"] = json!([]);
        let tied = put("v3", "1200", "/tie", &newer);
        let check = |direct: &mut Direct, reply| {
            forge.put(RELEASES, reply);
            direct.handle(Event::CheckBuilds);
            assert!(direct.screen().builds.checking);
            direct.pump("the check ended", |s| !s.builds.checking)
        };
        let offer = Some(BuildOffer {
            version: "v1".into(),
            size: candidate.len() as u64,
            repair: false,
            changed: false,
        });
        for refused in [
            json!([v1, missing]),
            json!([duplicate, v1]),
            json!([tied, v2, v1]),
        ] {
            let offered = check(&mut direct, Response::Body(json!([v1]).to_string()));
            assert_eq!(offered.builds.cards[1].offer, offer);
            let token = consent_for(&offered, "fast");
            for failure in [Response::Status(503), Response::Body("not JSON".into())] {
                let screen = check(&mut direct, failure);
                assert_eq!(screen.builds.cards[1].offer, offer);
                assert!(screen.builds.cards[1].problem.is_some());
            }
            let denied = check(&mut direct, Response::Body(refused.to_string()));
            assert_eq!(denied.builds.cards[1].offer, None);
            assert!(denied.builds.cards[1].problem.is_some());
            direct.handle(Event::InstallBuild(id.clone(), token, !existing));
            direct.wait("no stale transfer", |w| w.shelf.work.is_none());
            let paths: Vec<_> = forge
                .asked()
                .into_iter()
                .filter(|p| p != RELEASES)
                .collect();
            assert_eq!(paths, if existing { vec!["/old"] } else { vec![] });
            assert_eq!(direct.screen().builds.cards[1].installed, existing);
        }
        if existing {
            drop(direct);
            planned_after_restart(&fixture, &entry, b"old");
            direct = make();
        }
        let screen = check(&mut direct, Response::Body(json!([v2, v1]).to_string()));
        assert_eq!(
            screen.builds.cards[1].offer,
            Some(BuildOffer {
                version: "v2".into(),
                size: newer.len() as u64,
                repair: false,
                changed: false,
            })
        );
        let token = consent_for(&screen, "fast");
        direct.handle(Event::InstallBuild(id, token, false));
        direct.pump("the fresh offer installed", |s| {
            s.builds.cards[1] == installed("v2")
        });
        let paths: Vec<_> = forge
            .asked()
            .into_iter()
            .filter(|p| p != RELEASES)
            .collect();
        assert_eq!(
            paths,
            if existing {
                vec!["/old", "/latest"]
            } else {
                vec!["/latest"]
            }
        );
        assert_eq!(
            fs::read(
                fixture
                    .data()
                    .join(folder("fast"))
                    .join("v2/files/bin/run.exe")
            )
            .unwrap(),
            b"latest"
        );
    }
}

/// The answer to the warning holds for the source, whatever its maker publishes to check it with.
#[test]
fn a_release_that_gains_or_loses_its_list_of_sums_asks_nobody_again() {
    let fixture = Fixture::new();
    let forge = Forge::start();
    let archives = ["v1", "v2", "v3"].map(|tag| zip_of(&[("bin/run.exe", tag.as_bytes())]));
    let mut digest = [0; 32];
    digest.copy_from_slice(
        aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &archives[1]).as_ref(),
    );
    let list = format!("{}  engine.zip\n", fetch::Sha256::from(digest));
    forge.put("/sums", Response::Body(list.clone()));
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        looking_on(&forge, &Arc::default()),
        installing_from(&forge),
    );
    let mut answer = None;
    for (at, (tag, summed)) in [("v1", false), ("v2", true), ("v3", false)]
        .into_iter()
        .enumerate()
    {
        let archive = &archives[at];
        let path = format!("/{tag}");
        forge.put(&path, Response::File(archive.clone()));
        let mut assets = vec![("engine.zip", archive.len() as u64, forge.address(&path))];
        if summed {
            assets.push(("SHA256SUMS.txt", list.len() as u64, forge.address("/sums")));
        }
        let published = format!("2026-12-1{at}T03:38:44Z");
        let releases = json!([release(tag, false, &published, &assets)]);
        forge.put(RELEASES, Response::Body(releases.to_string()));
        direct.handle(Event::CheckBuilds);
        let offered = direct.pump("the release offered", |screen| {
            !screen.builds.checking && screen.builds.cards[1].offer.is_some()
        });
        // Only the first install answers the warning; the later ones go ahead unasked.
        let first = answer.is_none();
        assert_eq!(offered.builds.cards[1].ask_first, first, "{tag}");
        let token = consent_for(&offered, "fast");
        direct.handle(Event::InstallBuild(
            BuildRef::Id("fast".to_owned()),
            token,
            first,
        ));
        direct.pump("the release installed", |screen| {
            screen.builds.cards[1] == installed(tag)
        });
        let warned = fixture.settings().warned_sources;
        let kept = answer.get_or_insert_with(|| warned.clone());
        assert_eq!(*kept, warned, "{tag}");
        let exe = fixture
            .data()
            .join(folder("fast"))
            .join(format!("{tag}/files/bin/run.exe"));
        assert_eq!(fs::read(exe).unwrap(), tag.as_bytes());
    }
    let sums = forge.asked().iter().filter(|path| *path == "/sums").count();
    assert_eq!(sums, 1);
}

#[test]
fn a_scan_and_a_removal_belong_to_one_folder_and_one_published_installation() {
    for populated in [false, true] {
        for late in [false, true] {
            let fixture = Fixture::new();
            let first = served("v1", 100);
            let second = served("v2", 200);
            let mut direct = Direct::start(
                &fixture,
                Some(Maker::Nvidia),
                updates(&fixture.folders.config, &[fast()]),
                finding(&first.release, &Arc::default()),
                installing(&[&first]),
            );
            let id = BuildRef::Id("fast".into());
            let initial = consent_for(&direct.screen(), "fast");
            direct.handle(Event::InstallBuild(id.clone(), initial, true));
            direct.pump("first installed", |s| s.builds.cards[1].installed);
            let (look, seen) = direct.held_look();
            direct.worker.builds_seen(look, seen);
            let original = consent_for(&direct.screen(), "fast");
            let root = fixture.root.path().canonicalize().unwrap();
            let other = root.join("other");
            fs::create_dir_all(&other).unwrap();
            let build = direct.worker.listed("fast").unwrap();
            let put = |which: &Served| {
                engine_builds::install_with(
                    &fetch::Conduct::through(which.server.door),
                    &other,
                    &build,
                    &which.release,
                    &fetch::Cancel::default(),
                    &mut |_| {},
                )
                .unwrap()
            };
            if populated {
                put(&second);
            }
            let refused = fixture.root.path().join("file");
            fs::write(&refused, "not a folder").unwrap();
            direct.worker.change_data_folder(Some(refused));
            assert!(direct.worker.data_folder_problem.is_some());
            assert_eq!(direct.screen().builds.cards[1], installed("v1"));
            assert_eq!(fixture.settings().data_folder, None);
            let (old, old_seen) = direct.held_look();
            direct.worker.change_data_folder(Some(other.clone()));
            let (new, new_seen) = direct.held_look();
            let pending = direct.screen();
            let interim = consent_for(&pending, "fast");
            assert_ne!(interim, original);
            assert_eq!(pending.builds.cards[0], BuildCard::official(None, false));
            assert!(!pending.builds.cards[1].installed);
            direct.handle(Event::ChooseBuild(id.clone()));
            for token in [&original, &interim] {
                direct.handle(Event::RemoveBuild(id.clone(), token.clone()));
                assert!(direct.worker.shelf.work.is_none());
            }
            assert_eq!(fixture.settings().build, None);
            if late {
                direct.worker.builds_seen(new, new_seen);
                direct.worker.builds_seen(old, old_seen);
            } else {
                direct.worker.builds_seen(old, old_seen);
                assert_eq!(direct.screen().builds, pending.builds);
                direct.worker.builds_seen(new, new_seen);
            }
            let current = direct.screen();
            assert_eq!(
                current.builds.cards[0],
                BuildCard::official(Some(OFFICIAL.into()), false)
            );
            assert_eq!(current.builds.cards[1].installed, populated);
            assert_eq!(
                current.builds.cards[1].version.as_deref(),
                populated.then_some("v2")
            );
            let current_token = consent_for(&current, "fast");
            direct.handle(Event::RemoveBuild(id.clone(), original));
            assert!(direct.worker.shelf.work.is_none());
            if populated {
                direct.handle(Event::RemoveBuild(id.clone(), interim));
                assert!(direct.worker.shelf.work.is_none());
                let replaced = served_of("v2", 200, &[("bin/run.exe", b"replacement")]);
                let active = put(&replaced);
                direct.handle(Event::RemoveBuild(id.clone(), current_token.clone()));
                direct.wait("stale removal refused", |w| w.shelf.work.is_none());
                assert_eq!(
                    fs::read(active.root.join("bin/run.exe")).unwrap(),
                    b"replacement"
                );
                direct.worker.look_at_builds();
                let latest = direct.worker.shelf.looks;
                loop {
                    let (look, seen) = direct.held_look();
                    direct.worker.builds_seen(look, seen);
                    if look == latest {
                        break;
                    }
                }
                let fresh = consent_for(&direct.screen(), "fast");
                assert_ne!(fresh, current_token);
                direct.handle(Event::RemoveBuild(id, fresh));
                direct.wait("current removal", |w| w.shelf.work.is_none());
                assert_eq!(engine_builds::installed(&other, &build), None);
            } else {
                direct.handle(Event::ChooseBuild(id));
                assert_eq!(fixture.settings().build, None);
            }
            assert_eq!(
                fs::read(
                    fixture
                        .data()
                        .join(folder("fast"))
                        .join("v1/files/bin/run.exe")
                )
                .unwrap(),
                b"run v1"
            );
        }
    }
}

/// A check started before a failed install never clears its failure; a retry installs.
#[test]
fn a_late_check_does_not_clear_a_failed_installs_problem_and_a_retry_installs() {
    let fixture = Fixture::new();
    let (v1, v2) = (served("v1", 100), served("v2", 200));
    let script = scripted(0, {
        let v1 = v1.release.clone();
        move |_| Ok(v1.clone())
    });
    let attempts = Arc::new(AtomicUsize::new(0));
    let real = installing(&[&v1]);
    let install: Arc<InstallBuild> = {
        let attempts = Arc::clone(&attempts);
        Arc::new(
            move |data: &DataFolder,
                  build: &Build,
                  release: &Release,
                  cancel: &fetch::Cancel,
                  progress: &mut dyn FnMut(Fetched)| {
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    Err(InstallError::DiskFull {
                        path: std::path::PathBuf::from("data"),
                    })
                } else {
                    real(data, build, release, cancel, progress)
                }
            },
        )
    };
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        Arc::clone(&script.look_up),
        install,
    );
    direct.handle(Event::CheckBuilds);
    script
        .started
        .recv_timeout(WAIT)
        .expect("the check's look-up began");
    let screen = direct.screen();
    assert!(screen.builds.checking);
    let consent = consent_for(&screen, "fast");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent.clone(),
        true,
    ));
    let failed = direct.pump("the install failed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.problem.is_some() && card.work.is_none())
    });
    assert_eq!(
        failed.builds.cards[1].problem.as_deref(),
        Some("The drive filled up while getting Fast. Free some space, then try again.")
    );
    // The check started before the install answers with a newer release: it neither clears the
    // failure nor replaces the release the failed install found.
    script
        .answer
        .send(Ok(v2.release))
        .expect("the check's answer");
    let after_check = direct.pump("the check answered", |screen| !screen.builds.checking);
    assert_eq!(
        after_check.builds.cards[1].problem.as_deref(),
        Some("The drive filled up while getting Fast. Free some space, then try again.")
    );
    assert_eq!(
        after_check.builds.cards[1]
            .offer
            .as_ref()
            .map(|offer| offer.version.as_str()),
        Some("v1")
    );
    assert_eq!(script.calls.load(Ordering::SeqCst), 2);
    // The retry clears the failure and installs the release it found.
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let installed = direct.pump("Fast installed on retry", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed && card.problem.is_none())
    });
    assert_eq!(installed.builds.cards[1].version.as_deref(), Some("v1"));
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(script.calls.load(Ordering::SeqCst), 2);
    assert!(
        fixture
            .data()
            .join(folder("fast"))
            .join("v1/files/bin/run.exe")
            .exists()
    );
}

/// A check that answers before an install offers its release, and the install takes that
/// release without asking again.
#[test]
fn a_check_that_answers_before_an_install_offers_its_release_and_the_install_uses_it() {
    let fixture = Fixture::new();
    let v2 = served("v2", 200);
    let script = scripted(0, |_| Err(LookupError::Cancelled));
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        Arc::clone(&script.look_up),
        installing(&[&v2]),
    );
    direct.handle(Event::CheckBuilds);
    script
        .started
        .recv_timeout(WAIT)
        .expect("the check's look-up began");
    script
        .answer
        .send(Ok(v2.release))
        .expect("the check's answer");
    let offered = direct.pump("the release offered", |screen| {
        !screen.builds.checking
            && screen
                .builds
                .cards
                .get(1)
                .is_some_and(|card| card.offer.is_some())
    });
    assert_eq!(
        offered.builds.cards[1]
            .offer
            .as_ref()
            .map(|offer| offer.version.as_str()),
        Some("v2")
    );
    let consent = consent_for(&offered, "fast");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let installed = direct.pump("Fast installed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed)
    });
    assert_eq!(installed.builds.cards[1].version.as_deref(), Some("v2"));
    assert_eq!(script.calls.load(Ordering::SeqCst), 1);
    assert!(
        fixture
            .data()
            .join(folder("fast"))
            .join("v2/files/bin/run.exe")
            .exists()
    );
}

/// A slow check that answers while an install runs leaves the work and its result alone,
/// and a later check still brings the newer release.
#[test]
fn a_late_check_during_an_install_leaves_it_alone_and_a_later_check_applies() {
    let fixture = Fixture::new();
    let (v1, v2) = (served("v1", 100), served("v2", 200));
    let script = scripted(0, {
        let v1 = v1.release.clone();
        let v2 = v2.release;
        move |call| Ok(if call == 1 { v1.clone() } else { v2.clone() })
    });
    let real = installing(&[&v1]);
    let (reached_tx, reached) = mpsc::channel();
    let reached_tx = Arc::new(Mutex::new(reached_tx));
    let (let_go_tx, let_go) = mpsc::channel::<()>();
    let let_go = Arc::new(Mutex::new(let_go));
    let install: Arc<InstallBuild> = Arc::new(
        move |data: &DataFolder,
              build: &Build,
              release: &Release,
              cancel: &fetch::Cancel,
              progress: &mut dyn FnMut(Fetched)| {
            let _ = reached_tx.lock().expect("the reached sender").send(());
            let _ = let_go.lock().expect("the let-go gate").recv();
            real(data, build, release, cancel, progress)
        },
    );
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        Arc::clone(&script.look_up),
        install,
    );
    direct.handle(Event::CheckBuilds);
    script
        .started
        .recv_timeout(WAIT)
        .expect("the check's look-up began");
    let screen = direct.screen();
    assert!(screen.builds.checking);
    let consent = consent_for(&screen, "fast");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let working = direct.pump("the install started", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .and_then(|card| card.work)
            .is_some()
    });
    assert_eq!(working.builds.cards[1].work, Some(BuildWork::Starting));
    reached.recv_timeout(WAIT).expect("the install ran");
    script
        .answer
        .send(Err(LookupError::NoConnection {
            address: "https://forge.example".to_owned(),
            detail: "down".to_owned(),
        }))
        .expect("the check's answer");
    let still_working = direct.pump("the check answered during the install", |screen| {
        !screen.builds.checking
    });
    assert!(still_working.builds.cards[1].work.is_some());
    assert_eq!(still_working.builds.cards[1].problem, None);
    assert_eq!(
        still_working.builds.cards[1]
            .offer
            .as_ref()
            .map(|offer| offer.version.as_str()),
        Some("v1")
    );
    let_go_tx.send(()).expect("let the install go");
    let installed = direct.pump("Fast installed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed && card.problem.is_none())
    });
    assert_eq!(installed.builds.cards[1].version.as_deref(), Some("v1"));
    // A fresh check after the install offers the newer release.
    direct.handle(Event::CheckBuilds);
    let offered = direct.pump("the newer release offered", |screen| {
        !screen.builds.checking
            && screen.builds.cards.get(1).is_some_and(|card| {
                card.offer
                    .as_ref()
                    .is_some_and(|offer| offer.version == "v2")
            })
    });
    assert_eq!(offered.builds.cards[1].version.as_deref(), Some("v1"));
}

/// A slow check started before an update never replaces the update's release or its
/// result; a later check offers the newer release.
#[test]
fn a_late_check_around_an_update_leaves_its_result_alone_and_a_later_check_applies() {
    let fixture = Fixture::new();
    let (v1, v2, v3) = (served("v1", 100), served("v2", 200), served("v3", 300));
    let script = scripted(2, {
        let (v1, v2, v3) = (v1.release.clone(), v2.release.clone(), v3.release.clone());
        move |call| match call {
            0 => Ok(v1.clone()),
            1 => Ok(v2.clone()),
            _ => Ok(v3.clone()),
        }
    });
    let real = installing(&[&v1, &v2]);
    let (reached_tx, reached) = mpsc::channel();
    let reached_tx = Arc::new(Mutex::new(reached_tx));
    let (let_go_tx, let_go) = mpsc::channel::<()>();
    let let_go = Arc::new(Mutex::new(let_go));
    let install: Arc<InstallBuild> = Arc::new(
        move |data: &DataFolder,
              build: &Build,
              release: &Release,
              cancel: &fetch::Cancel,
              progress: &mut dyn FnMut(Fetched)| {
            if release.version.as_str() == "v2" {
                let _ = reached_tx.lock().expect("the reached sender").send(());
                let _ = let_go.lock().expect("the let-go gate").recv();
            }
            real(data, build, release, cancel, progress)
        },
    );
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        Arc::clone(&script.look_up),
        install,
    );
    let screen = direct.screen();
    let consent = consent_for(&screen, "fast");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent.clone(),
        true,
    ));
    direct.pump("Fast v1 installed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed && card.version.as_deref() == Some("v1"))
    });
    // A check finds the update before it starts.
    direct.handle(Event::CheckBuilds);
    direct.pump("the update offered", |screen| {
        !screen.builds.checking
            && screen.builds.cards.get(1).is_some_and(|card| {
                card.offer
                    .as_ref()
                    .is_some_and(|offer| offer.version == "v2")
            })
    });

    direct.handle(Event::CheckBuilds);
    script
        .started
        .recv_timeout(WAIT)
        .expect("the check's look-up began");
    let screen = direct.screen();
    assert!(screen.builds.checking);
    let current = consent_for(&screen, "fast");
    assert_ne!(current, consent);
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        current,
        false,
    ));
    reached.recv_timeout(WAIT).expect("the update ran");
    script
        .answer
        .send(Ok(v3.release))
        .expect("the check's answer");
    let working = direct.pump("the check answered during the update", |screen| {
        !screen.builds.checking
    });
    assert!(working.builds.cards[1].work.is_some());
    assert_eq!(working.builds.cards[1].problem, None);
    assert_eq!(
        working.builds.cards[1]
            .offer
            .as_ref()
            .map(|offer| offer.version.as_str()),
        Some("v2")
    );
    let_go_tx.send(()).expect("let the update go");
    let updated = direct.pump("Fast updated", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed && card.version.as_deref() == Some("v2"))
    });
    assert_eq!(updated.builds.cards[1].problem, None);
    assert!(
        !fixture.data().join(folder("fast")).join("v1").exists(),
        "v1 stays"
    );
    direct.handle(Event::CheckBuilds);
    let offered = direct.pump("the newer release offered", |screen| {
        !screen.builds.checking
            && screen.builds.cards.get(1).is_some_and(|card| {
                card.offer
                    .as_ref()
                    .is_some_and(|offer| offer.version == "v3")
            })
    });
    assert_eq!(offered.builds.cards[1].version.as_deref(), Some("v2"));
}

/// A slow check started before a removal never paints the removed build with a release,
/// and a later check offers the newer release.
#[test]
fn a_late_check_around_a_removal_leaves_it_removed_and_a_later_check_applies() {
    let fixture = Fixture::new();
    let (v1, v2, v3) = (served("v1", 100), served("v2", 200), served("v3", 300));
    let script = scripted(1, {
        let v1 = v1.release.clone();
        let v3 = v3.release;
        move |call| Ok(if call == 0 { v1.clone() } else { v3.clone() })
    });
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        Arc::clone(&script.look_up),
        installing(&[&v1]),
    );
    let screen = direct.screen();
    let consent = consent_for(&screen, "fast");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent.clone(),
        true,
    ));
    direct.pump("Fast v1 installed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed)
    });

    direct.handle(Event::CheckBuilds);
    script
        .started
        .recv_timeout(WAIT)
        .expect("the check's look-up began");
    let screen = direct.screen();
    assert!(screen.builds.checking);
    let current = consent_for(&screen, "fast");
    assert_ne!(current, consent);
    direct.handle(Event::RemoveBuild(BuildRef::Id("fast".to_owned()), current));
    let removed = direct.pump("Fast removed", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| !card.installed)
    });
    assert!(removed.builds.checking);
    script
        .answer
        .send(Ok(v2.release))
        .expect("the check's answer");
    let after_check = direct.pump("the check answered after the removal", |screen| {
        !screen.builds.checking
    });
    let card = &after_check.builds.cards[1];
    assert!(!card.installed);
    assert_eq!(card.problem, None);
    assert_eq!(
        card.offer.as_ref().map(|offer| offer.version.as_str()),
        Some("v1")
    );
    direct.handle(Event::CheckBuilds);
    let offered = direct.pump("the newer release offered", |screen| {
        !screen.builds.checking
            && screen.builds.cards.get(1).is_some_and(|card| {
                card.offer
                    .as_ref()
                    .is_some_and(|offer| offer.version == "v3")
            })
    });
    assert!(!offered.builds.cards[1].installed);
}

/// A check answer for an entry whose source changed never paints the changed entry, and a
/// check on the changed entry applies as usual.
#[test]
fn a_check_answer_for_an_old_source_never_paints_a_changed_entry() {
    for refusal in [false, true] {
        let fixture = Fixture::new();
        let v2 = served("v2", 200);
        let release = v2.release.clone();
        let script = scripted(0, move |_| {
            if refusal {
                Err(LookupError::NoConnection {
                    address: "https://forge.example".to_owned(),
                    detail: "down".to_owned(),
                })
            } else {
                Ok(release.clone())
            }
        });
        let first = entry("fast", "Fast", &[], &[]);
        let mut moved = first.clone();
        moved["repository"] = json!("https://forge.example/maker/fast-moved");
        let mut direct = Direct::start(
            &fixture,
            Some(Maker::Nvidia),
            updates(&fixture.folders.config, &[first]),
            Arc::clone(&script.look_up),
            installing(&[]),
        );
        direct.handle(Event::CheckBuilds);
        script
            .started
            .recv_timeout(WAIT)
            .expect("the check's look-up began");
        // The list changes the build's repository while the old check is still in flight.
        direct.swap_list(updates(&fixture.folders.config, &[moved]));
        let answer = if refusal {
            Err(LookupError::NoConnection {
                address: "https://forge.example".to_owned(),
                detail: "down".to_owned(),
            })
        } else {
            Ok(v2.release)
        };
        script.answer.send(answer).expect("the check's answer");
        let screen = direct.pump("the old check answered", |screen| !screen.builds.checking);
        let card = &screen.builds.cards[1];
        assert_eq!(card.id, BuildRef::Id("fast".to_owned()));
        assert_eq!(card.offer, None, "{refusal}");
        assert_eq!(card.problem, None, "{refusal}");
        direct.handle(Event::CheckBuilds);
        let screen = direct.pump("the changed entry's check answered", |screen| {
            !screen.builds.checking
                && screen.builds.cards.get(1).is_some_and(|card| {
                    if refusal {
                        card.problem.is_some()
                    } else {
                        card.offer.is_some()
                    }
                })
        });
        if refusal {
            assert_eq!(
                screen.builds.cards[1].problem.as_deref(),
                Some("forge.example is unreachable. Check your network.")
            );
        } else {
            assert_eq!(
                screen.builds.cards[1]
                    .offer
                    .as_ref()
                    .map(|offer| offer.version.as_str()),
                Some("v2")
            );
        }
    }
}

/// The data folder and the choice of a build in it count from the first screen on also while a game
/// started outside the window holds that folder, and once the game ends, with no look from the
/// person: a folder of their own is read then, never the one SixStar would have picked.
#[test]
fn an_outside_game_leaves_the_builds_and_logs_of_the_chosen_data_folder_shown() {
    let fixture = Fixture::new();
    let chosen = fixture.root.path().join("chosen");
    let mut settings = fixture.settings();
    settings.data_folder = Some(chosen.clone());
    settings.save(&fixture.folders.config).unwrap();
    let v1 = served("v1", 100);
    let start = || {
        Run::start(parts(
            &fixture,
            Some(Maker::Nvidia),
            updates(&fixture.folders.config, &[fast()]),
            finding(&v1.release, &Arc::default()),
            installing(&[&v1]),
        ))
    };
    let mut run = start();
    run.ready();
    install_fast(&mut run, "v1");
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);
    drop(run);
    fs::create_dir_all(chosen.join("logs")).unwrap();
    fs::write(chosen.join("logs/sixstar-run-000001.log"), "a line\n").unwrap();

    let game = launch::lock::GameLock::take(&chosen).unwrap().unwrap();
    let mut run = start();
    let playing = run.until("the outside game", |screen| {
        matches!(screen.stage, Stage::Blocked(_))
            && screen.builds.cards.get(1) == Some(&installed("v1"))
    });
    assert_eq!(playing.builds.chosen, 1);
    run.handle(Event::OpenLogs);
    let logs = run.until("Logs", |screen| screen.page == Page::Logs);
    assert_eq!(logs.logs.games.len(), 1);

    drop(game);
    let ended = run.until("the game ended", |screen| screen.stage == Stage::Ready);
    assert_eq!(ended.builds.cards.get(1), Some(&installed("v1")));
    assert_eq!(ended.builds.chosen, 1);
}

/// The person can leave the data folder a build installs into and come back meanwhile: the window
/// holds that folder itself, and says of no other window that it does.
#[test]
fn the_data_folder_can_be_taken_back_while_a_build_installs_into_it() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let real = installing(&[&v1]);
    let (let_go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let install: Arc<InstallBuild> = Arc::new(
        move |data: &DataFolder,
              build: &Build,
              release: &Release,
              cancel: &fetch::Cancel,
              progress: &mut dyn FnMut(Fetched)| {
            let gate = gate.lock().expect("the gate");
            gate.recv().expect("the test lets the install go");
            real(data, build, release, cancel, progress)
        },
    );
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        install,
    );
    let consent = consent_for(&direct.screen(), "fast");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let other = fixture.root.path().join("other");
    direct.worker.change_data_folder(Some(other.clone()));
    assert_eq!(direct.screen().more.folders.data_folder, Some(other));
    direct.worker.change_data_folder(None);
    let back = direct.screen();
    assert_eq!(back.more.folders.data_folder_problem, None);
    assert_eq!(
        back.more.folders.data_folder.as_deref(),
        Some(fixture.data())
    );
    assert_eq!(fixture.settings().data_folder, None);
    assert_eq!(back.builds.cards[1].work, Some(BuildWork::Starting));

    let_go.send(()).expect("let the install go");
    let done = direct.pump("Fast installed", |screen| screen.builds.cards[1].installed);
    assert_eq!(done.builds.cards[1], installed("v1"));
}

/// An install that finishes after the install target changed leaves the new target with
/// neither the old build's files nor its status; a fresh install there works.
#[test]
fn an_install_finishing_after_the_target_changed_leaves_the_new_target_untouched() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let asked = Arc::new(AtomicUsize::new(0));
    let real = installing(&[&v1]);
    let (reached_tx, reached) = mpsc::channel();
    let reached_tx = Arc::new(Mutex::new(reached_tx));
    let (let_go_tx, let_go) = mpsc::channel::<()>();
    let let_go = Arc::new(Mutex::new(let_go));
    let gated = Arc::new(AtomicBool::new(true));
    let install: Arc<InstallBuild> = Arc::new(
        move |data: &DataFolder,
              build: &Build,
              release: &Release,
              cancel: &fetch::Cancel,
              progress: &mut dyn FnMut(Fetched)| {
            if release.version.as_str() == "v1" && gated.swap(false, Ordering::SeqCst) {
                let _ = reached_tx.lock().expect("the reached sender").send(());
                let _ = let_go.lock().expect("the let-go gate").recv();
            }
            real(data, build, release, cancel, progress)
        },
    );
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &asked),
        install,
    );
    let screen = direct.screen();
    let consent = consent_for(&screen, "fast");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let working = direct.pump("the install started", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .and_then(|card| card.work)
            .is_some()
    });
    assert_eq!(working.builds.cards[1].work, Some(BuildWork::Starting));
    assert!(working.builds.busy);
    assert_eq!(working.builds.hidden_work, None);
    assert_eq!(working.builds.unavailable, None);
    reached.recv_timeout(WAIT).expect("the install ran");
    let other_data = fixture.root.path().join("other-data");
    direct.worker.change_data_folder(Some(other_data.clone()));
    let moved = direct.screen();
    assert_eq!(moved.builds.cards[1].work, None);
    assert!(!moved.builds.cards[1].installed);
    assert_eq!(moved.builds.cards[1].problem, None);
    assert!(moved.builds.busy);
    assert_eq!(moved.builds.hidden_work, Some(BuildWork::Starting));
    assert_eq!(
        moved.builds.unavailable.as_deref(),
        Some("A build is being installed or removed.")
    );
    let_go_tx.send(()).expect("let the install go");
    let after = direct.wait("the old install finished", |worker| {
        worker.shelf.work.is_none()
    });
    assert_eq!(after.builds.cards[1].work, None);
    assert!(!after.builds.cards[1].installed);
    assert_eq!(after.builds.cards[1].problem, None);
    assert!(!after.builds.busy);
    assert_eq!(after.builds.hidden_work, None);
    assert_eq!(after.builds.unavailable, None);
    assert!(fixture.data().join(folder("fast")).join("v1").exists());
    assert!(!other_data.join(folder("fast")).exists());

    // A fresh install in the new target installs there.
    let screen = direct.screen();
    let consent = consent_for(&screen, "fast");
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
        true,
    ));
    let installed = direct.pump("Fast installed in the new target", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| card.installed)
    });
    assert_eq!(installed.builds.cards[1].version.as_deref(), Some("v1"));
    assert!(
        other_data
            .join(folder("fast"))
            .join("v1/files/bin/run.exe")
            .exists()
    );
}

/// A build whose repository or executable changes while its install runs keeps its known
/// progress hidden, ignores the old result and error, stops when canceled, and permits current
/// work once it ends.
#[test]
fn an_install_whose_source_changes_keeps_hidden_progress_and_recovers() {
    for change in ["repository", "executable"] {
        let fixture = Fixture::new();
        let v1 = served_of(
            "v1",
            100,
            &[
                ("bin/run.exe", b"run".as_slice()),
                ("bin/other.exe", b"other".as_slice()),
            ],
        );
        let initial = fast();
        let mut moved = initial.clone();
        if change == "repository" {
            moved["repository"] = json!("https://forge.example/maker/fast-moved");
        } else {
            moved["executable"] = json!("bin/other.exe");
        }
        let recording = Recording::new();
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let started_tx = Arc::new(Mutex::new(started_tx));
        let (progress_tx, progress_rx) = mpsc::channel::<()>();
        let progress_rx = Arc::new(Mutex::new(Some(progress_rx)));
        let (finish_tx, finish_rx) = mpsc::channel::<()>();
        let finish_rx = Arc::new(Mutex::new(Some(finish_rx)));
        let cancelled = Arc::new(AtomicBool::new(false));
        let real = installing(&[&v1]);
        let old_source = Recorded::from_entry(&initial, None);
        let install: Arc<InstallBuild> = {
            let started_tx = Arc::clone(&started_tx);
            let progress_rx = Arc::clone(&progress_rx);
            let finish_rx = Arc::clone(&finish_rx);
            let cancelled = Arc::clone(&cancelled);
            Arc::new(
                move |data: &DataFolder,
                      build: &Build,
                      release: &Release,
                      cancel: &fetch::Cancel,
                      progress: &mut dyn FnMut(Fetched)| {
                    if Recorded::of(build, None) == old_source {
                        let _ = started_tx.lock().expect("the started sender").send(());
                        let go = progress_rx
                            .lock()
                            .expect("the progress gate")
                            .take()
                            .expect("one gated progress");
                        go.recv_timeout(WAIT).expect("the test's progress go");
                        progress(Fetched {
                            step: Step::Downloading,
                            done: 41,
                            total: 100,
                        });
                        let finish = finish_rx
                            .lock()
                            .expect("the finish gate")
                            .take()
                            .expect("one gated finish");
                        finish.recv_timeout(WAIT).expect("the test's finish go");
                        cancelled.store(cancel.is_cancelled(), Ordering::SeqCst);
                        Err(InstallError::DiskFull {
                            path: std::path::PathBuf::from("data"),
                        })
                    } else {
                        real(data, build, release, cancel, progress)
                    }
                },
            )
        };
        let mut direct =
            recording.direct_with(&fixture, std::slice::from_ref(&initial), &v1, install);
        let screen = direct.screen();
        let consent = consent_for(&screen, "fast");
        direct.handle(Event::InstallBuild(
            BuildRef::Id("fast".to_owned()),
            consent,
            true,
        ));
        let working = direct.pump("the install started", |screen| {
            screen.builds.cards.get(1).and_then(|card| card.work) == Some(BuildWork::Starting)
        });
        assert!(working.builds.busy, "{change}");
        assert_eq!(working.builds.hidden_work, None, "{change}");
        assert_eq!(working.builds.unavailable, None, "{change}");
        started_rx
            .recv_timeout(WAIT)
            .expect("the install reached its operation");
        direct.pump("the old source found its release", |screen| {
            screen
                .builds
                .cards
                .get(1)
                .is_some_and(|card| card.offer.is_some())
        });
        // Change only the build's source for the same id while work is under way.
        direct.swap_list(updates(
            &fixture.folders.config,
            std::slice::from_ref(&moved),
        ));
        let hidden = direct.screen();
        let card = &hidden.builds.cards[1];
        assert_eq!(card.id, BuildRef::Id("fast".to_owned()), "{change}");
        assert_eq!(card.work, None, "{change}");
        assert!(!card.installed, "{change}");
        assert_eq!(card.offer, None, "{change}");
        assert_eq!(card.problem, None, "{change}");
        assert!(hidden.builds.busy, "{change}");
        assert_eq!(
            hidden.builds.hidden_work,
            Some(BuildWork::Starting),
            "{change}"
        );
        assert!(has_unavailable(&hidden), "{change}");
        progress_tx
            .send(())
            .expect("let the install report progress");
        let progressed = direct.pump("the hidden install reported progress", |screen| {
            screen.builds.hidden_work
                == Some(BuildWork::Installing(Progress::Active {
                    done: 41,
                    total: 100,
                }))
        });
        assert_eq!(progressed.builds.cards[1].work, None, "{change}");
        assert_eq!(progressed.builds.cards[1].offer, None, "{change}");
        assert_eq!(progressed.builds.cards[1].problem, None, "{change}");
        assert!(progressed.builds.busy, "{change}");
        assert!(has_unavailable(&progressed), "{change}");
        direct.handle(Event::CancelBuild);
        finish_tx.send(()).expect("let the install finish");
        let ended = direct.wait("the hidden install ended", |worker| {
            worker.shelf.work.is_none()
        });
        assert!(
            cancelled.load(Ordering::SeqCst),
            "{change}: cancellation did not reach the install"
        );
        assert!(!ended.builds.busy, "{change}");
        assert_eq!(ended.builds.hidden_work, None, "{change}");
        assert_eq!(ended.builds.unavailable, None, "{change}");
        assert_eq!(ended.builds.cards[1].work, None, "{change}");
        assert_eq!(ended.builds.cards[1].problem, None, "{change}");
        assert!(!ended.builds.cards[1].installed, "{change}");
        assert!(!fixture.data().join(folder("fast")).exists(), "{change}");

        let screen = direct.screen();
        let current = consent_for(&screen, "fast");
        direct.handle(Event::InstallBuild(
            BuildRef::Id("fast".to_owned()),
            current,
            true,
        ));
        let installed = direct.pump("the moved Fast installed", |screen| {
            screen
                .builds
                .cards
                .get(1)
                .is_some_and(|card| card.installed)
        });
        assert!(!installed.builds.busy, "{change}");
        assert_eq!(installed.builds.hidden_work, None, "{change}");
        assert_eq!(
            installed.builds.cards[1].version.as_deref(),
            Some("v1"),
            "{change}"
        );
        assert_eq!(installed.builds.cards[1].problem, None, "{change}");
        let target = recorded_target(&fixture);
        assert_eq!(
            recording.calls(),
            [
                Recorded::from_entry(&initial, None),
                Recorded::from_entry(&initial, Some(target.as_path())),
                Recorded::from_entry(&moved, None),
                Recorded::from_entry(&moved, Some(target.as_path())),
            ],
            "{change}"
        );
        let new_executable = moved["executable"].as_str().expect("the moved executable");
        let source = if change == "repository" {
            "fast-moved"
        } else {
            "other-exe"
        };
        assert!(
            fixture
                .data()
                .join(folder(source))
                .join("v1/files")
                .join(new_executable)
                .exists(),
            "{change}"
        );
    }
}

/// An installed, chosen build plays with no look-up at all; the release found for its
/// install stays the only one asked for.
#[test]
fn an_installed_build_plays_offline_without_asking_any_host() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let offline = Arc::new(AtomicBool::new(false));
    let asked = Arc::new(AtomicUsize::new(0));
    let look_up: Arc<LookUp> = {
        let (release, offline, asked) =
            (v1.release.clone(), Arc::clone(&offline), Arc::clone(&asked));
        Arc::new(
            move |_: &Build, _: &fetch::Cancel| -> Result<Release, LookupError> {
                asked.fetch_add(1, Ordering::SeqCst);
                if offline.load(Ordering::SeqCst) {
                    Err(LookupError::NoConnection {
                        address: "https://forge.example".to_owned(),
                        detail: "offline".to_owned(),
                    })
                } else {
                    Ok(release.clone())
                }
            },
        )
    };
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        look_up,
        installing(&[&v1]),
    ));
    run.ready();
    install_fast(&mut run, "v1");
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);
    let asked_before = asked.load(Ordering::SeqCst);
    offline.store(true, Ordering::SeqCst);
    run.handle(Event::Play);
    let getting = run.until("Fast's step", |screen| {
        matches!(&screen.stage, Stage::Getting(getting) if getting.steps.iter().any(|step| step.name == "Fast v1"))
    });
    let Stage::Getting(getting) = getting.stage else {
        unreachable!("the screen waited for")
    };
    // It is installed, so nothing of it is left to download and its step is done from the start.
    assert_eq!(
        getting.steps,
        [Shown {
            name: "Fast v1".to_owned(),
            progress: Progress::Done,
        }]
    );
    run.until("Play ended", |screen| {
        matches!(screen.stage, Stage::Failed(_))
    });
    assert_eq!(fixture.prepared().as_deref(), Some("Some(\"fast v1\")"));
    assert_eq!(
        asked.load(Ordering::SeqCst),
        asked_before,
        "a host was asked while offline"
    );
}

/// Installs the build at `index` of the cards through the worker, answering its warning.
fn install_directly(direct: &mut Direct, id: &str, index: usize) {
    let consent = consent_for(&direct.screen(), id);
    direct.handle(Event::InstallBuild(
        BuildRef::Id(id.to_owned()),
        consent,
        true,
    ));
    direct.pump(&format!("{id} installed"), |screen| {
        screen.builds.cards[index].installed
    });
}

/// Looks at the data folder again, and takes no answer of an earlier look for this one's.
fn look_afresh(direct: &mut Direct) -> Screen {
    direct.worker.shelf.seen = None;
    direct.worker.look_at_builds();
    direct.wait("a fresh look", |worker| worker.shelf.seen.is_some())
}

/// Play refused for a chosen build whose files are gone keeps saying so while they are gone,
/// another build's install included. It stops once that very build is installed again, without
/// another Play.
#[test]
fn a_refusal_for_missing_files_leaves_when_that_build_is_installed_again() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(
            &fixture.folders.config,
            &[fast(), entry("wide", "Wide", &[], &[])],
        ),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    );
    install_directly(&mut direct, "fast", 1);
    direct.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    assert_eq!(direct.screen().builds.chosen, 1);
    fs::remove_dir_all(fixture.data().join(folder("fast"))).expect("remove Fast's files");

    direct.handle(Event::Play);
    let refused = direct.screen().stage;
    assert!(matches!(refused, Stage::Failed(_)), "{refused:?}");
    let looked = look_afresh(&mut direct);
    assert!(!looked.builds.cards[1].installed);
    assert_eq!(looked.stage, refused, "the files are still gone");

    install_directly(&mut direct, "wide", 2);
    assert_eq!(look_afresh(&mut direct).stage, refused, "Wide is not Fast");

    install_directly(&mut direct, "fast", 1);
    assert_eq!(direct.screen().stage, Stage::Ready);
    assert!(direct.worker.job.is_none());
    assert_eq!(fixture.prepared(), None, "nothing was played");
}

/// Files that come back without the window's doing count too, once they are looked for again.
#[test]
fn a_refusal_for_missing_files_leaves_when_a_look_finds_them() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    ));
    run.ready();
    install_fast(&mut run, "v1");
    run.handle(Event::ChooseBuild(BuildRef::Id("fast".to_owned())));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);
    let (files, aside) = (
        fixture.data().join(folder("fast")),
        fixture.root.path().join("aside"),
    );
    fs::rename(&files, &aside).expect("move Fast's files away");
    run.handle(Event::Play);
    run.until("Play refused", |screen| {
        matches!(screen.stage, Stage::Failed(_)) && !screen.builds.cards[1].installed
    });
    fs::rename(&aside, &files).expect("bring them back");
    run.launcher.came_to_front();
    run.until("ready again", |screen| screen.stage == Stage::Ready);
    assert_eq!(fixture.prepared(), None);
}

/// Another choice takes the sentence of a failed Play with it: of a build that was missing, and
/// of a start that did not come about. How a game ended stays through all of it.
#[test]
fn another_choice_takes_the_last_failure_away_and_leaves_a_crash() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[fast()]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    );
    let fast_chosen = || Event::ChooseBuild(BuildRef::Id("fast".to_owned()));
    let official = || Event::ChooseBuild(BuildRef::Official);
    install_directly(&mut direct, "fast", 1);

    // larp's official release did not start.
    direct.handle(Event::Play);
    direct.wait("the start failed", |worker| {
        worker.job.is_none() && matches!(worker.screen.stage, Stage::Failed(_))
    });
    direct.handle(official());
    assert!(
        matches!(direct.screen().stage, Stage::Failed(_)),
        "the same choice again changes nothing"
    );
    direct.handle(fast_chosen());
    assert_eq!(direct.screen().stage, Stage::Ready);

    // Fast is gone.
    fs::remove_dir_all(fixture.data().join(folder("fast"))).expect("remove Fast's files");
    direct.handle(Event::Play);
    assert!(matches!(direct.screen().stage, Stage::Failed(_)));
    direct.handle(official());
    assert_eq!(direct.screen().stage, Stage::Ready);

    // A crash is no failure to start.
    let crashed = Stage::Crashed(vec!["the last line".to_owned()]);
    direct.worker.after = Some(crate::ui::launcher::After {
        stage: crashed.clone(),
        failure: None,
        crash: None,
        played: None,
        no_backup: None,
    });
    look_afresh(&mut direct);
    install_directly(&mut direct, "fast", 1);
    direct.handle(fast_chosen());
    assert_eq!(direct.screen().builds.chosen, 1);
    assert_eq!(direct.screen().stage, crashed);
}

/// A data folder refused at Play is judged again when the window comes to the front, and its old
/// sentence is not said over the new verdict.
#[test]
fn a_refused_data_folder_that_is_whole_again_lets_play_start() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut run = Run::start(parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    ));
    run.ready();
    let aside = fixture.root.path().join("aside");
    fs::rename(fixture.data(), &aside).expect("move the data folder away");
    fs::write(fixture.data(), "not a folder").expect("put a file in its place");
    run.handle(Event::Play);
    run.until("the data folder refused", |screen| {
        matches!(screen.stage, Stage::Blocked(_) | Stage::Failed(_))
    });
    fs::remove_file(fixture.data()).expect("take the file away");
    fs::rename(&aside, fixture.data()).expect("bring the data folder back");
    run.launcher.came_to_front();
    run.until("ready again", |screen| screen.stage == Stage::Ready);
}

/// Leaves larp's official release whole in the data folder, as a finished download does.
fn place_official(data: &Path, larp: &fetch::Package) {
    let version = data.join("tools").join(&larp.name).join(&larp.version);
    fs::create_dir_all(version.join("files")).expect("make larp's folder");
    let record = json!({ "sha256": larp.sha256, "kind": larp.kind, "entries": [] });
    fs::write(version.join("record.json"), record.to_string()).expect("write larp's record");
}

/// The stand-in for a setup that brings larp and then waits for the test, and for a start that
/// fails after it.
fn bringing_larp(
    data: &DataFolder,
    files: &Files,
    host: &Host,
    _: &fetch::Cancel,
    report: &mut dyn FnMut(setup::Event),
) -> Result<Ready, SetupError> {
    report(setup::Event::Plan(vec![Planned {
        part: Part::Larp,
        version: files.larp.version.clone(),
        is_here: false,
        download: files.larp.size,
        size: files.larp.size,
    }]));
    place_official(data.path(), &files.larp);
    report(setup::Event::Done { part: Part::Larp });
    let end = Instant::now() + WAIT;
    while !host.person_home.join("go-on").exists() && Instant::now() < end {
        thread::sleep(Duration::from_millis(5));
    }
    Err(SetupError::Cancelled)
}

/// The official card says installed as soon as the first setup has brought larp, while the setup
/// goes on and after the start failed, without the window coming to the front.
#[test]
fn the_official_card_says_installed_once_the_first_setup_brought_larp() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut parts = parts(
        &fixture,
        Some(Maker::Nvidia),
        updates(&fixture.folders.config, &[]),
        finding(&v1.release, &Arc::default()),
        installing(&[&v1]),
    );
    parts.prepare = bringing_larp;
    let mut run = Run::start(parts);
    run.ready();
    let installed = BuildCard::official(Some(OFFICIAL.to_owned()), true);
    run.handle(Event::Play);
    let getting = run.until("larp installed", |screen| {
        screen.builds.cards.first() == Some(&installed)
    });
    assert!(
        matches!(getting.stage, Stage::Getting(_)),
        "{:?}",
        getting.stage
    );
    fs::write(fixture.root.path().join("go-on"), "").expect("let the setup go on");
    let failed = run.until("the start failed", |screen| {
        matches!(screen.stage, Stage::Failed(_))
    });
    assert_eq!(failed.builds.cards.first(), Some(&installed));
}

/// A look at the data folder that began before larp was there and answers after it does not take
/// the card back, and larp brought into the folder the person left says nothing about the one in
/// use.
#[test]
fn the_official_card_follows_the_data_folder_in_use_and_its_last_look() {
    for left in [false, true] {
        let fixture = Fixture::new();
        let v1 = served("v1", 100);
        let mut direct = Direct::start(
            &fixture,
            Some(Maker::Nvidia),
            updates(&fixture.folders.config, &[]),
            finding(&v1.release, &Arc::default()),
            installing(&[&v1]),
        );
        direct.worker.parts.prepare = bringing_larp;
        assert!(!direct.screen().builds.cards[0].installed);
        direct.worker.look_at_builds();
        let (look, before) = direct.held_look();

        direct.handle(Event::Play);
        assert!(direct.worker.job.is_some());
        if left {
            // Nothing the setup says is heard before the person has left its folder.
            let other = fixture.root.path().join("other");
            fs::create_dir_all(&other).expect("make another data folder");
            direct.worker.change_data_folder(Some(other.clone()));
            assert_eq!(direct.worker.data_folder(), Some(other));
        } else {
            direct.pump("larp installed", |screen| screen.builds.cards[0].installed);
        }
        direct.worker.builds_seen(look, before);
        fs::write(fixture.root.path().join("go-on"), "").expect("let the setup go on");
        direct.wait("the start failed", |worker| worker.job.is_none());
        assert!(
            fixture
                .data()
                .join("tools/larp")
                .join(OFFICIAL)
                .join("record.json")
                .is_file(),
            "larp came into the folder the setup began in"
        );
        let last = look_afresh(&mut direct);
        assert_eq!(
            last.builds.cards[0],
            BuildCard::official(Some(OFFICIAL.to_owned()), !left),
            "left: {left}"
        );
    }
}

/// The update thread over the built-in list with `builds` and `dropped` in it, asking no host.
fn updates_dropping(config: &Path, builds: &[Value], dropped: &Value) -> Arc<Updates> {
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["builds"] = Value::Array(builds.to_vec());
    list["dropped"] = dropped.clone();
    let key = Lists::open(config).trusted_key().to_owned();
    let lists = Lists::open_from(config, &key, &list.to_string()).expect("the list with drops");
    Arc::new(Updates::start(lists, config, None, false, |_| {}).expect("the update thread"))
}

/// An entry against Fast, for the versions given or for every one.
fn drops(reason: &str, versions: &[&str]) -> Value {
    let mut entry = json!({
        "kind": "build", "id": "fast", "repository": "https://forge.example/maker/fast",
        "reason": reason, "text": "It reads your files.",
    });
    if !versions.is_empty() {
        entry["versions"] = json!(versions);
    }
    entry
}

/// A window whose list offered Fast v1, which was installed and chosen in it.
fn fast_chosen(fixture: &Fixture, v1: &Served) -> Direct {
    fast_chosen_by(fixture, v1, updates(&fixture.folders.config, &[fast()]))
}

fn fast_chosen_by(fixture: &Fixture, v1: &Served, updates: Arc<Updates>) -> Direct {
    let mut direct = Direct::start(
        fixture,
        Some(Maker::Nvidia),
        updates,
        finding(&v1.release, &Arc::default()),
        installing(&[v1]),
    );
    let id = BuildRef::Id("fast".to_owned());
    let consent = consent_for(&direct.screen(), "fast");
    direct.handle(Event::InstallBuild(id.clone(), consent, true));
    direct.pump("Fast installed", |s| s.builds.cards[1].installed);
    direct.handle(Event::ChooseBuild(id));
    direct
}

/// Takes `updates` as a check that accepted a list does, up to the look at the data folder.
fn take_list(direct: &mut Direct, updates: Arc<Updates>) -> Screen {
    direct.swap_list(updates);
    look_afresh(direct)
}

/// Presses Play and gives what the setup was asked to get ready, once the stand-in ended it.
fn played(direct: &mut Direct, fixture: &Fixture) -> Option<String> {
    drop(fs::remove_file(fixture.root.path().join("prepared")));
    direct.handle(Event::Play);
    direct.wait("Play is over", |worker| {
        worker.job.is_none() && worker.play_kept.is_none()
    });
    fixture.prepared()
}

/// The list blocks the chosen build: nothing starts it, chooses it or brings it again, the
/// official larp does not take its place, and REMOVE is what its card is left with.
#[test]
fn a_blocked_build_is_started_by_no_press_and_can_be_removed() {
    for listed in [&[][..], &[fast()][..]] {
        let fixture = Fixture::new();
        let v1 = served("v1", 100);
        let mut direct = fast_chosen(&fixture, &v1);
        direct.worker.more.lists_off = true;
        let config = &fixture.folders.config;
        let dropped = json!([drops("malware", &["v1"])]);
        let screen = take_list(&mut direct, updates_dropping(config, listed, &dropped));
        let refused = Stage::Blocked(words::build_blocked("Fast", "It reads your files."));
        assert_eq!((screen.builds.chosen, &screen.stage), (1, &refused));
        // The jobs on the Windows folder run larp's official release.
        #[cfg(target_os = "linux")]
        assert_eq!(screen.more.proton.unavailable, None);
        let card = &screen.builds.cards[1];
        assert_eq!(card.problem, Some(words::blocked("It reads your files.")));
        assert!(card.installed && !card.can_start(), "{card:?}");
        assert_eq!((&card.offer, card.reason.as_str()), (&None, ""));

        let id = BuildRef::Id("fast".to_owned());
        let consent = consent_for(&screen, "fast");
        assert_eq!(played(&mut direct, &fixture), None);
        direct.handle(Event::TryBuild(id.clone(), consent.clone()));
        direct.handle(Event::InstallBuild(id.clone(), consent, true));
        direct.wait("nothing is under way", |worker| {
            worker.job.is_none() && worker.shelf.work.is_none()
        });
        assert_eq!(played(&mut direct, &fixture), None);
        let settings = fixture.settings();
        assert_eq!(settings.build.as_deref(), Some("fast"));
        assert!(settings.tried_sources.is_empty() && settings.broken_builds.is_empty());

        // Once the official larp is chosen, it cannot be chosen again.
        direct.handle(Event::ChooseBuild(BuildRef::Official));
        direct.handle(Event::ChooseBuild(id.clone()));
        assert_eq!(direct.screen().builds.chosen, 0);
        let consent = consent_for(&direct.screen(), "fast");
        assert!(fixture.data().join(folder("fast")).exists());
        direct.handle(Event::RemoveBuild(id, consent));
        direct.wait("the removal", |worker| worker.shelf.work.is_none());
        assert!(!fixture.data().join(folder("fast")).exists());
    }
}

/// Another window took a list while this one kept the focus: a press of Play starts nothing that
/// the list calls malware, whether the list still names the build or not, and also where the list
/// came while the press waited for the system check.
#[test]
fn a_press_of_play_goes_by_the_list_another_window_took() {
    for (still_listed, waited) in [(true, false), (false, false), (true, true)] {
        let fixture = Fixture::new();
        let v1 = served("v1", 100);
        let config = &fixture.folders.config;
        let key = Key::new();
        let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
        list["serial"] = json!(1);
        list["builds"] = json!([fast()]);
        let older = list.to_string();
        let open = || Lists::open_from(config, &key.public, &older).expect("the older list");
        let updates = Updates::start(open(), config, None, false, |_| {});
        let updates = Arc::new(updates.expect("the update thread"));
        let mut direct = fast_chosen_by(&fixture, &v1, updates);
        let report = direct.worker.report.clone();
        if waited {
            direct.worker.report = None;
            direct.handle(Event::Play);
            assert!(direct.worker.play_kept.is_some(), "the press waits");
        }

        list["serial"] = json!(2);
        list["dropped"] = json!([drops("malware", &["v1"])]);
        if !still_listed {
            list["builds"] = json!([]);
        }
        let newer = list.to_string();
        let signature = key.sign(newer.as_bytes());
        let taken = open().accept(newer.as_bytes(), &signature);
        assert_eq!(taken.expect("the newer list"), Accepted::New);

        if waited {
            direct.worker.report = report;
            direct.worker.go_on_with_play();
            direct.wait("Play is over", |worker| {
                worker.job.is_none() && worker.play_kept.is_none()
            });
        } else {
            played(&mut direct, &fixture);
        }
        let case = format!("still listed: {still_listed}, waited: {waited}");
        assert_eq!(fixture.prepared(), None, "{case}");
        let refused = Stage::Blocked("Fast is blocked: It reads your files.".to_owned());
        direct.pump("why Play is off", |screen| screen.stage == refused);
    }
}

/// A chosen build that the list drops and whose files are damaged or gone can be neither installed
/// nor repaired: the line beside Play gives the list's text.
#[test]
fn the_line_beside_play_gives_the_text_of_a_dropped_build_without_whole_files() {
    for (listed, reason, versions, gone, newest, name) in [
        (true, "discontinued", &[][..], true, "v1", "Fast"),
        (false, "broken", &[], true, "v1", "fast"),
        (true, "broken", &["v1"], false, "v1", "Fast"),
        (false, "discontinued", &["v1"], false, "v1", "Fast"),
        (true, "discontinued", &["v2"], true, "v2", "Fast"),
    ] {
        let case = format!("{reason} {versions:?}, listed {listed}, gone {gone}");
        let fixture = Fixture::new();
        let v1 = served("v1", 100);
        let mut direct = fast_chosen(&fixture, &v1);
        let newest = served(newest, 200);
        direct.worker.parts.look_up = finding(&newest.release, &Arc::default());
        direct.handle(Event::CheckBuilds);
        direct.wait("the check", |worker| worker.shelf.check.is_none());
        let maker = fixture.data().join(folder("fast"));
        if gone {
            fs::remove_dir_all(&maker).expect("take the build away");
        } else {
            let program = maker.join("v1/files/bin/run.exe");
            fs::remove_file(program).expect("damage the build");
        }
        let offers = if listed { vec![fast()] } else { Vec::new() };
        let dropped = json!([drops(reason, versions)]);
        let config = &fixture.folders.config;
        take_list(&mut direct, updates_dropping(config, &offers, &dropped));
        assert_eq!(played(&mut direct, &fixture), None, "{case}");
        let said = Stage::Failed(format!("{name}: It reads your files."));
        assert_eq!(direct.screen().stage, said, "{case}");
    }
}

/// A blocked build's card names no failed look-up at its maker, and still why REMOVE failed.
#[test]
fn a_blocked_builds_card_says_the_lists_text_and_no_failed_look_up() {
    for listed in [&[][..], &[fast()][..]] {
        let fixture = Fixture::new();
        let v1 = served("v1", 100);
        let mut direct = fast_chosen(&fixture, &v1);
        direct.worker.parts.look_up = Arc::new(|_, _| {
            Err(LookupError::NoConnection {
                address: "https://forge.example/maker/fast".to_owned(),
                detail: "no route".to_owned(),
            })
        });
        direct.handle(Event::CheckBuilds);
        let screen = direct.wait("the check", |worker| worker.shelf.check.is_none());
        let failed = screen.builds.cards[1].problem.clone();
        assert!(failed.is_some(), "the look-up failed");

        let config = &fixture.folders.config;
        let dropped = json!([drops("malware", &["v1"])]);
        let screen = take_list(&mut direct, updates_dropping(config, listed, &dropped));
        let blocked = "Blocked: It reads your files.";
        assert_eq!(screen.builds.cards[1].problem.as_deref(), Some(blocked));

        let problems = &mut direct.worker.shelf.problems;
        let problem = problems.get_mut("fast").expect("the failed look-up");
        problem.sentence = "It stays.".to_owned();
        let card = &direct.screen().builds.cards[1];
        let kept = format!("{blocked} It stays.");
        assert_eq!(card.problem.as_deref(), Some(&*kept));
    }
}

/// A version the list blocks is neither offered in place of the one in use nor brought by a press
/// of INSTALL that looks its release up first; the version in use goes on.
#[test]
fn a_blocked_newest_release_is_neither_offered_nor_installed() {
    let fixture = Fixture::new();
    let (v1, v2) = (served("v1", 100), served("v2", 200));
    let mut direct = fast_chosen(&fixture, &v1);
    direct.worker.parts.look_up = finding(&v2.release, &Arc::default());
    direct.worker.parts.install_build = installing(&[&v2]);
    let config = fixture.folders.config.clone();
    let blocked = json!([drops("malware", &["v2"])]);
    take_list(&mut direct, updates_dropping(&config, &[fast()], &blocked));
    direct.handle(Event::CheckBuilds);
    let screen = direct.wait("the check", |worker| worker.shelf.check.is_none());
    assert_eq!(direct.worker.shelf.newest["fast"].1.version, "v2");
    let card = &screen.builds.cards[1];
    assert_eq!(
        (&card.offer, &card.problem, card.gray),
        (&None, &None, false)
    );
    let started = played(&mut direct, &fixture);
    assert_eq!(started.as_deref(), Some("Some(\"fast v1\")"));

    // Without the entry the same release is offered.
    let screen = take_list(
        &mut direct,
        updates_dropping(&config, &[fast()], &json!([])),
    );
    assert!(screen.builds.cards[1].offer.is_some());

    // Removed, the build stands there with why, and INSTALL brings nothing.
    let id = BuildRef::Id("fast".to_owned());
    let screen = take_list(&mut direct, updates_dropping(&config, &[fast()], &blocked));
    direct.handle(Event::RemoveBuild(id.clone(), consent_for(&screen, "fast")));
    direct.wait("the removal", |worker| worker.shelf.work.is_none());
    let screen = direct.screen();
    let card = &screen.builds.cards[1];
    assert_eq!(card.problem, Some(words::blocked("It reads your files.")));
    assert!(card.gray && card.offer.is_none(), "{card:?}");
    for known in [true, false] {
        if !known {
            direct.worker.shelf.newest.clear();
        }
        let consent = consent_for(&direct.screen(), "fast");
        direct.handle(Event::InstallBuild(id.clone(), consent, true));
        direct.wait("the install", |worker| worker.shelf.work.is_none());
        let brought = fixture.data().join(folder("fast")).join("v2");
        assert!(!brought.exists(), "known: {known}");
    }
}

/// Play asks once whether to start a version the list calls broken, starts nothing before the
/// yes, and keeps the yes over a restart.
#[test]
fn a_broken_version_asks_once_and_then_starts() {
    let fixture = Fixture::new();
    let v1 = served("v1", 100);
    let mut direct = fast_chosen(&fixture, &v1);
    let config = fixture.folders.config.clone();
    let broken = json!([drops("broken", &[])]);
    let screen = take_list(&mut direct, updates_dropping(&config, &[], &broken));
    let card = &screen.builds.cards[1];
    assert_eq!(card.reason, "It reads your files.");
    assert!(card.can_start() && card.problem.is_none(), "{card:?}");
    assert_eq!(screen.builds.broken_asked, 0, "only a press of Play asks");
    for presses in 1..=2 {
        assert_eq!(played(&mut direct, &fixture), None);
        assert_eq!(direct.screen().builds.broken_asked, presses);
    }
    // Later looks at the disk ask nothing by themselves.
    let screen = look_afresh(&mut direct);
    assert_eq!(screen.builds.broken_asked, 2);
    assert!(fixture.settings().broken_builds.is_empty());

    let id = BuildRef::Id("fast".to_owned());
    direct.handle(Event::TryBuild(id, consent_for(&screen, "fast")));
    direct.wait("Play is over", |worker| {
        worker.job.is_none() && worker.play_kept.is_none()
    });
    assert_eq!(fixture.prepared().as_deref(), Some("Some(\"fast v1\")"));
    drop(direct);

    let mut reopened = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates_dropping(&config, &[], &broken),
        finding(&v1.release, &Arc::default()),
        installing(&[]),
    );
    let started = played(&mut reopened, &fixture);
    assert_eq!(started.as_deref(), Some("Some(\"fast v1\")"));
    assert_eq!(reopened.screen().builds.broken_asked, 0);
}

/// The list named another series of Fast's releases once, so both lie on the disk: the yes to a
/// broken version is about the one Play starts, whichever folder comes first.
#[test]
fn the_yes_to_a_broken_build_is_for_the_source_that_play_starts() {
    for (older, newer) in [("v1", "v2"), ("v2", "v1")] {
        let fixture = Fixture::new();
        let (v1, v2) = (served("v1", 100), served("v2", 200));
        let config = fixture.folders.config.clone();
        let series = |prefix: &str| {
            let mut build = fast();
            build["tag_prefix"] = json!(prefix);
            updates(&config, &[build])
        };
        let mut direct = fast_chosen_by(&fixture, &v1, series(older));
        direct.worker.parts.look_up = finding(&v2.release, &Arc::default());
        direct.worker.parts.install_build = installing(&[&v2]);
        take_list(&mut direct, series(newer));
        install_directly(&mut direct, "fast", 1);

        let broken = json!([drops("broken", &[])]);
        take_list(&mut direct, updates_dropping(&config, &[], &broken));
        assert_eq!(played(&mut direct, &fixture), None);
        let id = BuildRef::Id("fast".to_owned());
        let consent = consent_for(&direct.screen(), "fast");
        direct.handle(Event::TryBuild(id, consent));
        direct.wait("Play is over", |worker| {
            worker.job.is_none() && worker.play_kept.is_none()
        });
        let started = fixture.prepared();
        assert_eq!(started.as_deref(), Some("Some(\"fast v2\")"), "{older}");
    }
}

/// The repository of a build the list drops cannot be added by its link, in any spelling, and no
/// host is asked; another repository of the same maker can.
#[test]
fn the_link_of_a_dropped_build_cannot_be_added() {
    let fixture = Fixture::new();
    let dropped = json!([drops("malware", &[])]);
    let mut direct = Direct::start(
        &fixture,
        Some(Maker::Nvidia),
        updates_dropping(&fixture.folders.config, &[], &dropped),
        Arc::new(|_, _| panic!("a host was asked")),
        installing(&[]),
    );
    direct.handle(Event::OpenAddBuild);
    for link in [
        "https://forge.example/maker/fast",
        "https://forge.example/maker/fast/",
        "https://forge.example/maker/fast.git",
        "https://FORGE.example/maker/Fast",
    ] {
        direct.handle(Event::AddOwnBuild(link.to_owned()));
        let add = direct.screen().builds.add;
        let blocked = words::blocked("It reads your files.");
        assert_eq!(add.refused, blocked, "{link}");
        assert_eq!(add.question, None, "{link}");
    }
    direct.handle(Event::AddOwnBuild(
        "https://forge.example/maker/faster".to_owned(),
    ));
    let add = direct.screen().builds.add;
    assert_eq!(add.refused, "");
    assert!(add.question.is_some());
}
