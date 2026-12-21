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

use crate::engine::builds::{self as engine_builds, InstallError, LookupError, Release};
use crate::engine::fetch::{self, Archive, Progress as Fetched, Step};
use crate::engine::find;
use crate::engine::hardware::{
    Card, Driver, DriverId, Kind as CardKind, Maker, Needs, Report, Sandbox,
};
use crate::engine::launch;
use crate::engine::list::{Build, Lists};
use crate::engine::setup::{self, Files, Host, Part, Planned, Ready, SetupError};
use crate::engine::state::{DataFolder, Folders, Settings};
use crate::engine::test_server::Server;
use crate::engine::update::Updates;
use crate::ui::launcher::{InstallBuild, Launcher, LookUp, Message, Parts, Worker};
use crate::ui::portal::Portal;
use crate::ui::screen::{
    BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Event, Page, Progress, Screen, Stage,
    Step as Shown,
};

const WAIT: Duration = Duration::from_secs(20);
/// How a repository refuses a build's release.
type Refusal = fn(&Build) -> LookupError;
const BUILT_IN: &str = include_str!("../../../src/engine/list/built-in.json");
/// larp's release that the built-in list names for an AMD, NVIDIA or Intel card on Linux.
const OFFICIAL: &str = "v1.3.1";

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
        asset: asset.clone(),
        size: archive.len() as u64,
        address: server.address(&asset),
        archive: Archive::Zip,
    };
    Served { release, server }
}

/// A look-up that finds `release` and counts the asks.
fn finding(release: &Release, asked: &Arc<AtomicUsize>) -> Arc<LookUp> {
    let (release, asked) = (release.clone(), Arc::clone(asked));
    Arc::new(move |_: &Build, _: &fetch::Cancel| {
        asked.fetch_add(1, Ordering::SeqCst);
        Ok(release.clone())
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
            download: 0,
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
        check: Arc::new(move |_: &Needs| Report {
            cards: Vec::new(),
            card: maker.map(card),
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            problems: Vec::new(),
        }),
        trial: Arc::new(|| Sandbox::Works),
        log: Arc::new(|_: &str| {}),
        prepare: noting_the_build,
        reset: |_, _, _, _, _| Err(SetupError::Cancelled),
        winecfg: |_, _, _, _, _, _| Err(SetupError::Cancelled),
        start: |_, _, _| Err(launch::StartError::AlreadyRunning),
        updates: Some(updates),
        look_up,
        install_build,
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
    /// order, and going to another place and back shows a screen after them.
    fn settled(&mut self) -> Screen {
        self.handle(Event::OpenSaves);
        self.until("the Saves page", |screen| screen.page == Page::Saves);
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
                Message::Event(event) => self.worker.event(event),
                _ => panic!("{what}: a message this test does not feed"),
            }
        }
    }

    fn handle(&mut self, event: Event) {
        self.worker.event(event);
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

/// The cards are larp's official release, then the builds the list offers this card's
/// maker in the list's order: the AMD one in place of the one for every other maker.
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
    let cases = [
        (
            Some(Maker::Amd),
            vec![
                official(),
                listed("quick-red", "Quick Red"),
                listed("wide", "Wide"),
            ],
        ),
        (
            Some(Maker::Nvidia),
            vec![official(), listed("quick", "Quick"), listed("wide", "Wide")],
        ),
        // No card named: the larp release every Linux card maker shares is picked, and the
        // builds for every other maker show.
        (
            None,
            vec![official(), listed("quick", "Quick"), listed("wide", "Wide")],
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
    assert!(!fixture.data().join("tools/build-fast").exists());
    assert_eq!(fixture.settings().build, None);
    assert_eq!(fixture.settings().warned_builds, BTreeSet::new());

    install_fast(&mut run, "v1");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(
        fixture.settings().warned_builds,
        BTreeSet::from(["fast".to_owned()])
    );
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

    fs::remove_dir_all(fixture.data().join("tools/build-fast")).expect("remove Fast's files");
    run.handle(Event::Play);
    let refused = run.until("Play refused", |screen| {
        matches!(screen.stage, Stage::Failed(_))
    });
    assert_eq!(
        refused.stage,
        Stage::Failed(
            "Fast isn't installed. Install it on the Builds page, or pick another build.".into()
        )
    );
    // The Builds page is told too: its card no longer says installed.
    run.until("Fast not installed on its card", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| !card.installed)
    });
    assert_eq!(fixture.prepared(), None, "the setup ran");
    assert_eq!(refused.builds.chosen, 1);
    assert_eq!(fixture.settings().build.as_deref(), Some("fast"));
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
    assert_eq!(
        getting.steps,
        [Shown {
            name: "Fast v1".to_owned(),
            progress: Progress::Waiting,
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
        fs::read(fixture.data().join("tools/build-fast/v2/files/bin/run.exe")).expect("v2's exe"),
        b"run v2"
    );
    assert!(
        !fixture.data().join("tools/build-fast/v1").exists(),
        "v1 stays"
    );
}

/// REMOVE removes only that build's files, keeps the saves, the other builds and the choice.
#[test]
fn a_removed_build_takes_only_its_own_files_and_the_choice_stays() {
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
    let saves = fixture.data().join("game/data");
    fs::create_dir_all(&saves).expect("make the saves");
    fs::write(saves.join("save-1"), b"a save").expect("write a save");

    let consent = run.consent("fast");
    run.handle(Event::RemoveBuild(BuildRef::Id("fast".to_owned()), consent));
    let removed = run.until("Fast removed", |screen| {
        screen.builds.cards.get(1)
            == Some(&BuildCard {
                offer: Some(BuildOffer {
                    version: "v1".to_owned(),
                    size: v1.release.size,
                }),
                ask_first: false,
                ..listed("fast", "Fast")
            })
    });
    assert_eq!(removed.builds.chosen, 1);
    assert_eq!(fixture.settings().build.as_deref(), Some("fast"));
    assert!(!fixture.data().join("tools/build-fast").exists());
    assert!(fixture.data().join("tools/build-wide").exists());
    assert_eq!(
        removed.builds.cards.get(2).map(|card| card.installed),
        Some(true)
    );
    assert_eq!(fs::read(saves.join("save-1")).expect("the save"), b"a save");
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
            }),
            ask_first: false,
            ..listed("fast", "Fast")
        })
    );
    assert!(!fixture.data().join("tools/build-fast").exists());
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
    assert_eq!(fixture.settings().warned_builds, BTreeSet::new());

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
    assert!(!fixture.data().join("tools/build-fast").exists());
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
            }),
            ask_first: false,
            problem: Some(
                "The drive filled up while getting Fast. Free some space, then try again."
                    .to_owned()
            ),
            ..listed("fast", "Fast")
        })
    );
    assert!(!fixture.data().join("tools/build-fast").exists());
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
    assert!(!fixture.data().join("tools/build-fast").exists());
    assert_eq!(fixture.settings().warned_builds, BTreeSet::new());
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
    run.ready();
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
    assert_eq!(fixture.settings().warned_builds, BTreeSet::new());
    assert_eq!(fixture.settings().build, None);
    assert!(!fixture.data().join("tools/build-fast").exists());
    assert!(!fixture.data().join("tools/build-other").exists());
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
    assert_eq!(
        fixture.settings().warned_builds,
        BTreeSet::from(["other".to_owned()])
    );
    assert!(fixture.data().join("tools/build-other").exists());
    assert!(!fixture.data().join("tools/build-fast").exists());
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

    // The card maker changes to NVIDIA: Pad is no longer offered and Plain still is.
    direct.worker.known_card = Some(card(Maker::Nvidia));
    let screen = direct.screen();
    assert_eq!(screen.builds.cards.len(), 2);
    assert_eq!(screen.builds.cards[1].id, BuildRef::Id("plain".to_owned()));
    assert!(
        !screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id("pad".to_owned()))
    );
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
    assert!(fixture.data().join("tools/build-pad/v1").exists());
    assert!(fixture.data().join("tools/build-plain/v1").exists());
    assert_eq!(
        fixture.settings().warned_builds,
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
    assert!(!fixture.data().join("tools/build-plain").exists());
    assert!(fixture.data().join("tools/build-pad/v1").exists());
    assert_eq!(
        fixture.settings().warned_builds,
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
    assert_eq!(fixture.settings().warned_builds, BTreeSet::new());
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
    assert_eq!(
        fixture.settings().warned_builds,
        BTreeSet::from(["fast".to_owned()])
    );
    // A remove consent goes stale the same way when the source changes under it.
    direct.swap_list(updates(&fixture.folders.config, &[moved_again]));
    direct.handle(Event::RemoveBuild(BuildRef::Id("fast".to_owned()), fresh));
    assert!(direct.worker.shelf.work.is_none());
    assert!(fixture.data().join("tools/build-fast/v1").exists());
    let screen = direct.screen();
    let fresh = consent_for(&screen, "fast");
    direct.handle(Event::RemoveBuild(BuildRef::Id("fast".to_owned()), fresh));
    direct.pump("Fast removed from the moved source", |screen| {
        screen
            .builds
            .cards
            .get(1)
            .is_some_and(|card| !card.installed)
    });
    assert!(!fixture.data().join("tools/build-fast").exists());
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
            .join("tools/build-fast/v1/files/bin/other.exe")
            .exists()
    );
    assert_eq!(
        fixture.settings().warned_builds,
        BTreeSet::from(["fast".to_owned()])
    );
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
    assert_eq!(fixture.settings().warned_builds, BTreeSet::new());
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
            .join("tools/build-fast/v1/files/bin/run.exe")
            .exists()
    );
    assert!(!fixture.data().join("tools/build-fast").exists());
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
                Ok(release.clone())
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
            .join("tools/build-fast/v1/files/bin/run.exe")
            .exists()
    );
    assert!(!fixture.data().join("tools/build-wide").exists());
    assert_eq!(
        fixture.settings().warned_builds,
        BTreeSet::from(["fast".to_owned()])
    );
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
            .join("tools/build-fast/v1/files/bin/run.exe")
            .exists()
    );
    assert!(!fixture.data().join("tools/build-wide").exists());
    assert_eq!(
        fixture.settings().warned_builds,
        BTreeSet::from(["fast".to_owned()])
    );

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
    assert!(!fixture.data().join("tools/build-wide").exists());
    assert_eq!(
        fixture.settings().warned_builds,
        BTreeSet::from(["fast".to_owned()])
    );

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
            .join("tools/build-wide/v1/files/bin/run.exe")
            .exists()
    );
    assert_eq!(
        fixture.settings().warned_builds,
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
    assert_eq!(
        fixture.settings().warned_builds,
        BTreeSet::from(["fast".to_owned()])
    );
    direct.handle(Event::InstallBuild(
        BuildRef::Id("wide".to_owned()),
        wide_consent.clone(),
        false,
    ));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(direct.worker.shelf.work.is_none());
    assert!(!fixture.data().join("tools/build-wide").exists());
    assert_eq!(
        fixture.settings().warned_builds,
        BTreeSet::from(["fast".to_owned()])
    );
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
        fixture.settings().warned_builds,
        BTreeSet::from(["fast".to_owned(), "wide".to_owned()])
    );
    assert!(fixture.data().join("tools/build-wide").exists());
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
            .join("tools/build-fast/v1/files/bin/run.exe")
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
            .join("tools/build-fast/v2/files/bin/run.exe")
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
    direct.handle(Event::InstallBuild(
        BuildRef::Id("fast".to_owned()),
        consent,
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
        !fixture.data().join("tools/build-fast/v1").exists(),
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
    direct.handle(Event::RemoveBuild(BuildRef::Id("fast".to_owned()), consent));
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
    assert!(fixture.data().join("tools/build-fast/v1").exists());
    assert!(!other_data.join("tools/build-fast").exists());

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
            .join("tools/build-fast/v1/files/bin/run.exe")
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
        assert!(
            !fixture.data().join("tools/build-fast").exists(),
            "{change}"
        );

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
        assert!(
            fixture
                .data()
                .join("tools/build-fast/v1/files")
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
    assert_eq!(
        getting.steps,
        [Shown {
            name: "Fast v1".to_owned(),
            progress: Progress::Waiting,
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
