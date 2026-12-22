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
use crate::ui::launcher::{InstallBuild, Launcher, LookUp, Parts};
use crate::ui::portal::Portal;
use crate::ui::screen::{
    BuildCard, BuildOffer, BuildSource, BuildWork, Event, Page, Progress, Screen, Stage,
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
        fs::write(game.join(crate::engine::find::CONFIG_FILE), b"<Game/>").expect("config");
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
    let archive = zip_of(&[
        ("bin/run.exe", run.as_bytes()),
        ("bin/shader-replace/a.dxil", b"shader".as_slice()),
    ]);
    let server = Server::of(&archive);
    let release = Release {
        version: version.to_owned(),
        published,
        asset: "fast-win64.zip".to_owned(),
        size: archive.len() as u64,
        address: server.address("fast-win64.zip"),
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
}

/// A build of the list on its card, as nothing is known of it yet but the list.
fn listed(name: &str) -> BuildCard {
    BuildCard {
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
        ..listed("Fast")
    }
}

fn fast() -> Value {
    entry("fast", "Fast", &[], &[])
}

/// Installs Fast from `served` through the window, answering its warning, and gives the screen
/// that shows it installed.
fn install_fast(run: &mut Run, version: &str) -> Screen {
    run.handle(Event::InstallBuild(1, true));
    run.until("Fast installed", |screen| {
        screen.builds.cards.get(1) == Some(&installed(version))
    })
}

/// B3-a: the cards are larp's official release, then the builds the list offers this card's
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
            vec![official(), listed("Quick Red"), listed("Wide")],
        ),
        (
            Some(Maker::Nvidia),
            vec![official(), listed("Quick"), listed("Wide")],
        ),
        // No card named: the larp release every Linux card maker shares is picked, and the
        // builds for every other maker show.
        (None, vec![official(), listed("Quick"), listed("Wide")]),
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

/// B3-b and B3-e: a build is installed only after its warning was answered, once; then it can be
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
        screen.builds.cards.get(1) == Some(&listed("Fast"))
    });

    // Unasked and unanswered, an install asks no host and writes nothing.
    run.handle(Event::InstallBuild(1, false));
    // Not installed, it cannot be chosen.
    run.handle(Event::ChooseBuild(1));
    let settled = run.settled();
    assert_eq!(settled.builds.cards.get(1), Some(&listed("Fast")));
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

    run.handle(Event::ChooseBuild(1));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);
    assert_eq!(fixture.settings().build.as_deref(), Some("fast"));
    // Back to larp's official release, and to Fast again.
    run.handle(Event::ChooseBuild(0));
    run.until("larp chosen", |screen| screen.builds.chosen == 0);
    assert_eq!(fixture.settings().build, None);
    run.handle(Event::ChooseBuild(1));
    run.until("Fast chosen", |screen| screen.builds.chosen == 1);

    drop(run);
    let mut run = start();
    let screen = run.until("Fast chosen after a restart", |screen| {
        screen.builds.cards.get(1) == Some(&installed("v1"))
    });
    assert_eq!(screen.builds.chosen, 1);
}

/// B3-b: Play with the chosen build's files gone from the disk is refused with a sentence that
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
    run.handle(Event::ChooseBuild(1));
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

/// B3-d: with an installed build chosen, Play gets ready with that build in larp's place and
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

    run.handle(Event::ChooseBuild(1));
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

/// B3-f': a release refused for its downloads says so under the card, naming the build and the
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

/// B3-f: CHECK FOR UPDATES asks the build's repository and offers the newer release with its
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
    run.handle(Event::InstallBuild(1, false));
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

#[test]
fn manual_receipts_use_the_install_even_before_the_card_and_survive_removal() {
    use crate::engine::saves::{Build as SavedBuild, Kind, Saves};
    use crate::ui::launcher::{Message, Worker};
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
    run.handle(Event::ChooseBuild(1));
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
    engine_builds::remove(&data, "fast").unwrap();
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
    worker.event(Event::ChooseBuild(0));
    worker.show();
    receive(&mut worker);
    let absent = manual(&mut worker);
    assert_eq!(absent[0].build, SavedBuild::official("unknown"));
    assert_eq!(absent[1..], after);
    let official = Files::for_start(
        worker.updates.as_deref().unwrap(),
        None,
        &worker.more.proton,
    )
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

/// B3-f: REMOVE removes only that build's files, keeps the saves, the other builds and the choice.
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
    run.handle(Event::InstallBuild(2, true));
    run.until("Wide installed", |screen| {
        screen
            .builds
            .cards
            .get(2)
            .is_some_and(|card| card.installed)
    });
    run.handle(Event::ChooseBuild(1));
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

    run.handle(Event::RemoveBuild(1));
    let removed = run.until("Fast removed", |screen| {
        screen.builds.cards.get(1)
            == Some(&BuildCard {
                offer: Some(BuildOffer {
                    version: "v1".to_owned(),
                    size: v1.release.size,
                }),
                ask_first: false,
                ..listed("Fast")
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
    install_fast(&mut run, "v1");
    drop(run);
    let mut state = State::open(fixture.folders).unwrap();
    let store = Saves::open(state.judge().unwrap(), state.settings()).unwrap();
    assert!(store.is_private());
    assert_eq!(store.inspect().unwrap().stored, ["fast"]);
    assert_eq!(fs::read(&own).expect("the stored save"), b"a save");
}

/// B3-d and B3-e: a cancelled install leaves the build as it was; while it runs Play waits and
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
    run.handle(Event::InstallBuild(1, true));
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
    run.handle(Event::InstallBuild(2, true));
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
            ..listed("Fast")
        })
    );
    assert!(!fixture.data().join("tools/build-fast").exists());
    assert!(
        !matches!(after.stage, Stage::Blocked(_)),
        "{:?}",
        after.stage
    );
}

/// B3-f: while Play gets the game ready, builds are not installed, removed or checked, and the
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
    run.handle(Event::Play);
    let getting = run.until("getting ready", |screen| {
        matches!(screen.stage, Stage::Getting(_))
    });
    assert_eq!(
        getting.builds.unavailable.as_deref(),
        Some("Builds can't change while the game is getting ready.")
    );
    run.handle(Event::InstallBuild(1, true));
    run.handle(Event::CheckBuilds);
    let settled = run.settled();
    assert_eq!(asked.load(Ordering::SeqCst), 0, "a host was asked");
    assert_eq!(settled.builds.cards.get(1), Some(&listed("Fast")));
    assert!(!settled.builds.checking);
    assert_eq!(fixture.settings().warned_builds, BTreeSet::new());

    run.handle(Event::CancelGetting);
    let ended = run.until("the setup ended", |screen| {
        !matches!(screen.stage, Stage::Getting(_))
    });
    assert_eq!(ended.builds.unavailable, None);
}

/// B3-e: while an install looks up its release, its card shows the work, Play waits, another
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
    run.handle(Event::InstallBuild(1, true));
    let underway = run.until("the look-up under way", |screen| {
        screen.builds.cards.get(1).and_then(|card| card.work) == Some(BuildWork::Starting)
    });
    assert_eq!(
        underway.stage,
        Stage::Blocked("A build is being installed or removed.".into())
    );
    // Another install or a removal waits for this one.
    run.handle(Event::InstallBuild(2, true));
    run.handle(Event::RemoveBuild(2));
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
            ..listed("Fast")
        })
    );
    assert!(!fixture.data().join("tools/build-fast").exists());
    assert!(
        !matches!(after.stage, Stage::Blocked(_)),
        "{:?}",
        after.stage
    );
}

/// B3-d: a failed install says why under the card and keeps the build as it was.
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
    run.handle(Event::InstallBuild(1, true));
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
            ..listed("Fast")
        })
    );
    assert!(!fixture.data().join("tools/build-fast").exists());
}

/// B3-f: with the folders held by another launcher, the Builds page says why it cannot change.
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

    second.handle(Event::InstallBuild(1, true));
    let settled = second.settled();
    assert_eq!(settled.builds.cards.get(1).and_then(|card| card.work), None);
    assert!(!fixture.data().join("tools/build-fast").exists());
    assert_eq!(fixture.settings().warned_builds, BTreeSet::new());
    drop(second);
    drop(first);
}

/// B3-b: a control letter in the chosen build's id from the settings file is printed plain.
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
