//! The own builds on the Builds page in the launcher's thread: adding by a link and its one
//! question, the file and program rows, installing, choosing, removing, the refresh check and
//! what the line beside Play says.

use std::fs;
use std::io::{Cursor, Write};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use super::super::sources::SourceDoor;
use super::super::{CheckRun, Message, Parts, Worker};
use crate::engine::builds::tests::{Answer, Forge};
use crate::engine::builds::{self, FileRule, OwnBuild};
use crate::engine::fetch;
use crate::engine::find;
use crate::engine::hardware::{
    Card, Driver, DriverId, Kind as CardKind, Maker, Needs, Report, Sandbox, SystemFacts,
};
use crate::engine::launch;
use crate::engine::list::{Build, Lists};
use crate::engine::setup::{self, Files, Host, Ready, SetupError};
use crate::engine::state::{DataFolder, Folders, Settings};
use crate::engine::update::Updates;
use crate::ui::launcher::{test_day, test_person};
use crate::ui::portal::Portal;
use crate::ui::screen::{BuildRef, BuildSource, Event, FileChoice, Screen};

const WAIT: Duration = Duration::from_secs(20);
const DATE: &str = "2026-12-13T03:38:44Z";
const LINK: &str = "https://forge.example/maker/larp";

fn updates_with(config: &std::path::Path, extra_builds: Vec<Value>) -> Arc<Updates> {
    updates_dropping(config, extra_builds, json!([]))
}

fn updates_dropping(
    config: &std::path::Path,
    extra_builds: Vec<Value>,
    dropped: Value,
) -> Arc<Updates> {
    let mut list: Value =
        serde_json::from_str(include_str!("../../../src/engine/list/built-in.json"))
            .expect("the built-in list");
    list["hosts"] = json!(["https://127.0.0.1/"]);
    list["builds"] = Value::Array(extra_builds);
    list["dropped"] = dropped;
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

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, content) in entries {
        let options = SimpleFileOptions::default().unix_permissions(0o755);
        archive.start_file(name, options).expect("pack a file");
        archive.write_all(content).expect("write a file");
    }
    archive.finish().expect("end the archive").into_inner()
}

fn larp_zip(payload: &[u8]) -> Vec<u8> {
    let mut program = b"MZ".to_vec();
    program.extend_from_slice(payload);
    zip(&[("bin/larp.exe", &program)])
}

fn releases_path(repository: &str) -> String {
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

fn served(forge: &Forge, name: &str, bytes: &[u8]) -> Value {
    forge.put(&format!("/files/{name}"), Answer::File(bytes.to_vec()));
    json!({
        "id": 7,
        "name": name,
        "size": bytes.len() as u64,
        "browser_download_url": forge.address(&format!("/files/{name}")),
    })
}

fn release_list(tag: &str, assets: &[Value]) -> String {
    release_list_at(tag, DATE, assets)
}

fn release_list_at(tag: &str, published: &str, assets: &[Value]) -> String {
    json!([{
        "id": 1,
        "tag_name": tag,
        "name": format!("a release {tag}"),
        "draft": false,
        "prerelease": false,
        "published_at": published,
        "assets": assets,
    }])
    .to_string()
}

fn serve(forge: &Forge, repository: &str, tag: &str, assets: &[Value]) {
    serve_at(forge, repository, tag, DATE, assets);
}

fn serve_at(forge: &Forge, repository: &str, tag: &str, published: &str, assets: &[Value]) {
    forge.put(
        &releases_path(repository),
        Answer::Body(release_list_at(tag, published, assets)),
    );
}

struct Direct {
    worker: Worker,
    messages: mpsc::Receiver<Message>,
    updates: Arc<Updates>,
    folders: Folders,
    root: tempfile::TempDir,
}

fn build_parts(root: &std::path::Path, folders: Folders, updates: Arc<Updates>) -> Parts {
    Parts {
        folders: Ok(folders),
        home: Some(root.to_owned()),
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
        updates: Some(updates),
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
    }
}

impl Direct {
    fn start(extra_builds: Vec<Value>) -> Self {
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
        let updates = updates_with(&folders.config, extra_builds);
        Self::open(root, folders, updates)
    }

    fn open(root: tempfile::TempDir, folders: Folders, updates: Arc<Updates>) -> Self {
        let (sender, messages) = mpsc::channel();
        let parts = build_parts(root.path(), folders.clone(), Arc::clone(&updates));
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        worker.check = CheckRun::Running;
        worker.look_at_builds();
        Self {
            worker,
            messages,
            updates,
            folders,
            root,
        }
    }

    fn restart(self) -> Self {
        let Self {
            worker,
            messages,
            updates,
            folders,
            root,
        } = self;
        drop(worker);
        drop(messages);
        Self::open(root, folders, updates)
    }

    fn settings(&self) -> Settings {
        Settings::load(&self.folders.config).settings
    }

    fn data(&self) -> std::path::PathBuf {
        self.worker.data_folder().expect("the data folder")
    }

    fn show(&mut self) -> Screen {
        self.worker.show();
        self.worker.screen.clone()
    }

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
                Message::BuildsSeen(look, seen) => self.worker.builds_seen(look, seen),
                Message::BuildWorked(number, worked) => self.worker.build_worked(number, worked),
                Message::LookedUpOwn(check, id, repository, maker, answer) => {
                    self.worker
                        .own_looked_up(check, &id, &repository, maker, *answer);
                }
                Message::OwnLooked(id, repository, source, maker, stamp, answer) => {
                    self.worker
                        .own_looked(&id, &repository, &source, maker, stamp, *answer);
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

    fn door(&mut self, forge: &Forge) {
        self.worker.source_door = Some(SourceDoor {
            pace: forge.pace(),
            conduct: forge.conduct(),
        });
    }

    /// The own card of the repository `link` on the screen, by its own build id.
    fn own_card_index(&self, link: &str) -> usize {
        let id = OwnBuild::new(link, true).expect("an entry").id();
        self.worker
            .screen
            .builds
            .cards
            .iter()
            .position(|card| card.id == BuildRef::Id(id.clone()))
            .unwrap_or_else(|| panic!("no card for {link}"))
    }

    fn card_index_of_repo(&self, link: &str) -> usize {
        self.own_card_index(link)
    }

    /// The screen where the own card of `link` is as `wanted` says.
    fn pump_own(
        &mut self,
        what: &str,
        link: &str,
        wanted: impl Fn(&Screen, usize) -> bool,
    ) -> Screen {
        let id = OwnBuild::new(link, true).expect("an entry").id();
        let end = Instant::now() + WAIT;
        loop {
            self.worker.show();
            if let Some(index) = self
                .worker
                .screen
                .builds
                .cards
                .iter()
                .position(|card| card.id == BuildRef::Id(id.clone()))
                && wanted(&self.worker.screen, index)
            {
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
                Message::BuildsSeen(look, seen) => self.worker.builds_seen(look, seen),
                Message::BuildWorked(number, worked) => self.worker.build_worked(number, worked),
                Message::LookedUpOwn(check, id, repository, maker, answer) => {
                    self.worker
                        .own_looked_up(check, &id, &repository, maker, *answer);
                }
                Message::OwnLooked(id, repository, source, maker, stamp, answer) => {
                    self.worker
                        .own_looked(&id, &repository, &source, maker, stamp, *answer);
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

/// Adds `link` through the box and its question and waits for its lookup to answer.
fn add_own(direct: &mut Direct, link: &str) -> Screen {
    direct.worker.event(Event::OpenAddBuild);
    let open = direct.show();
    assert!(open.builds.add.open);
    direct.worker.event(Event::AddOwnBuild(link.to_owned()));
    let asked = direct.show();
    let question = asked.builds.add.question.clone().expect("the question");
    assert!(asked.builds.add.open, "the box stands under the question");
    direct.worker.event(Event::AnswerAddBuild(true));
    drop(question);
    direct.pump_own("the own build added and looked up", link, |screen, _| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id(OwnBuild::new(link, true).expect("entry").id()))
            && screen
                .builds
                .own
                .values()
                .any(|own| own.confirmed && own.file_choice.is_some())
            || screen.builds.cards.iter().any(|card| {
                card.id == BuildRef::Id(OwnBuild::new(link, true).expect("entry").id())
                    && card.offer.is_some()
            })
    })
}

#[test]
fn adding_an_own_build_asks_once_installs_chooses_and_starts_it() {
    let forge = Forge::start();
    let zip = larp_zip(b"the fork");
    serve(&forge, LINK, "v1.3.1", &[served(&forge, "fast.zip", &zip)]);
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);

    // The ADD BUILD box opens with no question until ADD is pressed.
    direct.worker.event(Event::OpenAddBuild);
    let open = direct.show();
    assert!(open.builds.add.open);
    assert!(open.builds.add.question.is_none());

    // A link that is no repository link is refused under the field; nobody is asked.
    for bad in [
        "https://192.168.1.2/a/b",
        "https://localhost/a/b",
        "http://host/a/b",
        "https://forge.example/maker/larp?x=1",
        "https://user@forge.example/maker/larp",
        "https://forge.example:8443/maker/larp",
        "https://forge.example/maker/larp#readme",
    ] {
        direct.worker.event(Event::AddOwnBuild(bad.to_owned()));
        let refused = direct.show();
        assert_eq!(
            refused.builds.add.refused,
            "That isn't a repository link. Use one like https://host/owner/name.",
            "{bad}"
        );
        assert!(refused.builds.add.question.is_none(), "{bad}");
        assert!(
            forge.asked().is_empty(),
            "{bad}: no request leaves the program"
        );
    }

    // Every form the box takes asks about the same repository, before any host is asked; host
    // case goes and owner and name stay as typed.
    for (form, repository, title) in [
        (LINK.to_owned(), LINK, "Add larp?"),
        (format!("  {LINK}  "), LINK, "Add larp?"),
        (
            "HTTPS://FORGE.EXAMPLE/Maker/Larp".to_owned(),
            "https://forge.example/Maker/Larp",
            "Add Larp?",
        ),
        (format!("{LINK}.git"), LINK, "Add larp?"),
        (format!("{LINK}/releases/tag/v1.3.1"), LINK, "Add larp?"),
    ] {
        direct.worker.event(Event::AddOwnBuild(form.clone()));
        let asked = direct.show();
        let question = asked.builds.add.question.clone().expect("the question");
        assert_eq!(question.repository, repository, "{form:?}");
        assert_eq!(question.title, title, "{form:?}");
        assert_eq!(asked.builds.add.link, form, "{form:?}");
        assert!(
            forge.asked().is_empty(),
            "{form:?}: no request before the yes"
        );
    }

    // ADD asks the one question before any host is asked; CANCEL keeps the link in the box.
    direct
        .worker
        .event(Event::AddOwnBuild(format!("  {LINK}  ")));
    let asked = direct.show();
    let question = asked.builds.add.question.clone().expect("the question");
    assert_eq!(question.title, "Add larp?");
    assert_eq!(
        question.text,
        "forge.example/maker/larp isn't on SixStar's list, and nobody checked its files. \
         They run inside the sandbox."
    );
    assert_eq!(asked.builds.add.link.trim(), LINK);
    assert!(forge.asked().is_empty(), "no request before the yes");
    direct.worker.event(Event::AnswerAddBuild(false));
    let cancelled = direct.show();
    assert!(cancelled.builds.add.question.is_none());
    assert!(cancelled.builds.add.open, "CANCEL returns to the box");
    assert_eq!(cancelled.builds.add.link.trim(), LINK);
    assert!(direct.settings().own_builds.is_empty(), "nothing written");
    assert_eq!(forge.asked(), [] as [String; 0]);

    // ADD on the question keeps the yes at once, closes the box and asks the maker.
    direct.worker.event(Event::AddOwnBuild(LINK.to_owned()));
    direct.worker.event(Event::AnswerAddBuild(true));
    let saved = direct.pump("the own build added", |screen| !screen.builds.add.open);
    assert_eq!(saved.builds.add.link, "");
    let on_disk = direct.settings();
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    let entry = on_disk.own_builds.find_id(&id).expect("the entry");
    assert!(entry.confirmed);
    assert_eq!(entry.file_rule, None);
    assert_eq!(entry.program, None);

    // Its maker answers: the card stands with its name, line, shield and size.
    let offered = direct.pump_own("the offer", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let index = direct.card_index_of_repo(LINK);
    let card = &offered.builds.cards[index];
    assert_eq!(card.source, BuildSource::Own);
    assert_eq!(card.name, "larp");
    assert_eq!(card.line, "forge.example/maker");
    assert!(!card.installed);
    assert!(!card.ask_first, "its yes is kept");
    assert!(!card.gray);
    let offer = card.offer.as_ref().expect("the offer");
    assert_eq!(
        (offer.version.as_str(), offer.size),
        ("v1.3.1", zip.len() as u64)
    );
    assert_eq!(
        direct
            .settings()
            .own_builds
            .find_id(&id)
            .expect("entry")
            .file_rule,
        Some(FileRule::Name("fast.zip".into()))
    );
    assert_eq!(offered.builds.cards[0].source, BuildSource::Official);
    assert_eq!(
        direct.worker.screen.builds.cards[index].id,
        BuildRef::Id(id.clone())
    );

    // The window's Play asks the same rule as the commands: chosen before it is installed, it
    // refuses with its name.
    let data = direct.data();
    let mut early = direct.worker.more.clone();
    early.build = Some(id.clone());
    let error = direct
        .worker
        .start_files(&direct.updates, &early, &data)
        .expect_err("not installed yet");
    assert!(
        error.to_string().contains("larp (forge.example/maker)"),
        "{error}"
    );

    // INSTALL asks nothing more: the consent its card showed starts the download.
    let consent = offered.builds.consents[index].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Id(id.clone()),
        consent,
        false,
    ));
    let installed = direct.pump_own("installed", LINK, |screen, index| {
        screen.builds.cards[index].installed && screen.builds.cards[index].offer.is_none()
    });
    let card = &installed.builds.cards[direct.card_index_of_repo(LINK)];
    assert!(card.installed);
    assert_eq!(card.version.as_deref(), Some("v1.3.1"));
    assert!(card.can_start());
    let on_disk = direct.settings();
    assert_eq!(
        on_disk
            .own_builds
            .find_id(&id)
            .expect("entry")
            .program
            .as_deref(),
        Some("bin/larp.exe")
    );
    let files = direct
        .worker
        .start_files(&direct.updates, &direct.worker.more, &data)
        .expect("the official larp still starts before USE");
    assert_eq!(files.build, None, "the own build is not chosen yet");

    // USE chooses it for Play: the next start uses it.
    direct
        .worker
        .event(Event::ChooseBuild(BuildRef::Id(id.clone())));
    let chosen = direct.pump("chosen", |screen| {
        screen.builds.cards[screen.builds.chosen].id == BuildRef::Id(id.clone())
    });
    assert_eq!(
        chosen.builds.cards[chosen.builds.chosen].source,
        BuildSource::Own
    );
    assert_eq!(direct.settings().build.as_deref(), Some(id.as_str()));
    let files = direct
        .worker
        .start_files(&direct.updates, &direct.worker.more, &data)
        .expect("the played own build starts");
    assert_eq!(
        files.build.as_ref().map(|b| b.id.as_str()),
        Some(id.as_str())
    );
    assert_eq!(
        files.build.as_ref().map(|b| b.executable.as_path()),
        Some(std::path::Path::new("bin/larp.exe"))
    );
}

#[test]
fn a_link_already_on_a_card_closes_the_box_and_reveals_that_card() {
    let forge = Forge::start();
    let zip = larp_zip(b"the fork");
    serve(&forge, LINK, "v1.3.1", &[served(&forge, "fast.zip", &zip)]);
    let listed = json!({
        "id": "fast",
        "name": "Fast",
        "line": "A fork.",
        "repository": "https://forge.example/maker/listed",
        "executable": "bin/run.exe",
        "systems": ["linux"],
        "makers": [],
        "not_makers": [],
    });
    let gray = json!({
        "id": "gray",
        "name": "Gray",
        "line": "Another system's fork.",
        "repository": "https://forge.example/maker/gray",
        "executable": "bin/run.exe",
        "systems": ["windows"],
        "makers": [],
        "not_makers": [],
    });
    let mut direct = Direct::start(vec![listed, gray]);
    direct.door(&forge);
    drop(add_own(&mut direct, LINK));
    drop(direct.pump("there is an own card", |screen| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.source == BuildSource::Own)
    }));

    // The same link in another case and a deeper path opens its card, nothing new is added.
    let reveal = direct.worker.screen.builds.reveal;
    direct.worker.event(Event::OpenAddBuild);
    direct.worker.event(Event::AddOwnBuild(
        "HTTPS://FORGE.EXAMPLE/Maker/Larp/releases".to_owned(),
    ));
    let shown = direct.show();
    assert!(!shown.builds.add.open, "the box closes");
    assert!(shown.builds.add.question.is_none());
    assert_eq!(direct.settings().own_builds.iter().count(), 1);
    let own_index = direct.card_index_of_repo(LINK);
    assert_eq!(shown.builds.reveal, reveal.wrapping_add(1));
    assert_eq!(shown.builds.reveal_card, Some(own_index));

    // The official larp's links go to the official card.
    for official in [
        "https://git.larpcity.xyz/larpcity/larp",
        "https://github.com/larpcity/larp",
    ] {
        direct.worker.event(Event::OpenAddBuild);
        direct.worker.event(Event::AddOwnBuild(official.to_owned()));
        let shown = direct.show();
        assert!(!shown.builds.add.open, "{official}");
        assert_eq!(shown.builds.reveal_card, Some(0), "{official}");
    }
    // A listed build's link goes to that build's card.
    direct.worker.event(Event::OpenAddBuild);
    direct.worker.event(Event::AddOwnBuild(
        "https://forge.example/maker/listed/releases".to_owned(),
    ));
    let shown = direct.show();
    let listed_index = shown
        .builds
        .cards
        .iter()
        .position(|card| card.id == BuildRef::Id("fast".to_owned()))
        .expect("the listed card");
    assert_eq!(shown.builds.reveal_card, Some(listed_index));
    assert_eq!(direct.settings().own_builds.iter().count(), 1);
    // A gray listed build's link goes to that gray card too.
    direct.worker.event(Event::OpenAddBuild);
    direct.worker.event(Event::AddOwnBuild(
        "https://forge.example/maker/gray".to_owned(),
    ));
    let shown = direct.show();
    let gray_index = shown
        .builds
        .cards
        .iter()
        .position(|card| card.id == BuildRef::Id("gray".to_owned()))
        .expect("the gray card");
    assert!(shown.builds.cards[gray_index].gray);
    assert_eq!(shown.builds.reveal_card, Some(gray_index));
    assert_eq!(direct.settings().own_builds.iter().count(), 1);
}

#[test]
fn which_file_rows_pick_other_file_and_rule_mismatch() {
    let forge = Forge::start();
    let first = larp_zip(b"first");
    let second = larp_zip(b"second");
    serve(
        &forge,
        LINK,
        "v1",
        &[
            served(&forge, "first.zip", &first),
            served(&forge, "second.zip", &second),
        ],
    );
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    // ADD and the answer: the lookup finds two archives, so the card lists them.
    direct.worker.event(Event::OpenAddBuild);
    direct.worker.event(Event::AddOwnBuild(LINK.to_owned()));
    direct.worker.event(Event::AnswerAddBuild(true));
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    let listed = direct.pump_own("which file", LINK, |screen, index| {
        screen
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.file_choice.is_some())
    });
    let index = direct.card_index_of_repo(LINK);
    let card = &listed.builds.cards[index];
    assert_eq!(card.offer, None);
    let own = listed.builds.own.get(&index).expect("the own card");
    assert_eq!(
        own.file_choice,
        Some(FileChoice {
            title: "Which file?".to_owned(),
            rows: vec![
                crate::ui::screen::FileRow {
                    name: "first.zip".to_owned(),
                    size: first.len() as u64,
                },
                crate::ui::screen::FileRow {
                    name: "second.zip".to_owned(),
                    size: second.len() as u64,
                },
            ],
        })
    );
    assert!(!own.other_file);
    assert!(own.confirmed);
    let asked = forge.asked();
    // A press picks one and downloads nothing.
    direct.worker.event(Event::PickOwnFile(
        BuildRef::Id(id.clone()),
        "second.zip".to_owned(),
    ));
    let picked = direct.pump_own("picked", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    assert_eq!(forge.asked(), asked, "a pick asks and downloads nothing");
    let index = direct.card_index_of_repo(LINK);
    let card = &picked.builds.cards[index];
    assert_eq!(
        card.offer.as_ref().map(|offer| offer.size),
        Some(second.len() as u64)
    );
    let own = picked.builds.own.get(&index).expect("the own card");
    assert!(own.file_choice.is_none());
    assert!(
        own.other_file,
        "the quiet OTHER FILE button stands beside INSTALL"
    );
    assert_eq!(
        direct
            .settings()
            .own_builds
            .find_id(&id)
            .expect("entry")
            .file_rule,
        Some(FileRule::Name("second.zip".into()))
    );
    // OTHER FILE shows the rows again.
    direct
        .worker
        .event(Event::OtherOwnFile(BuildRef::Id(id.clone())));
    let rows = direct.pump_own("the rows again", LINK, |screen, index| {
        screen
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.file_choice.is_some())
    });
    let own = rows
        .builds
        .own
        .get(&direct.card_index_of_repo(LINK))
        .expect("own");
    assert_eq!(
        own.file_choice.as_ref().map(|choice| choice.rows.len()),
        Some(2)
    );
    assert!(!own.other_file);
    // Install it, then a later release whose rule matches nothing asks with its version.
    direct.worker.event(Event::PickOwnFile(
        BuildRef::Id(id.clone()),
        "second.zip".to_owned(),
    ));
    let picked = direct.pump_own("picked again", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let consent = picked.builds.consents[direct.card_index_of_repo(LINK)].clone();
    direct
        .worker
        .event(Event::InstallBuild(BuildRef::Id(id), consent, false));
    drop(direct.pump_own("installed", LINK, |screen, index| {
        screen.builds.cards[index].installed && screen.builds.cards[index].offer.is_none()
    }));
    serve(
        &forge,
        LINK,
        "v2",
        &[served(&forge, "renamed.zip", &[1, 2, 3])],
    );
    direct.worker.event(Event::CheckBuilds);
    let later = direct.pump_own("the renamed release", LINK, |screen, index| {
        screen.builds.own.get(&index).is_some_and(|own| {
            own.file_choice
                .as_ref()
                .is_some_and(|choice| choice.title.starts_with("Which file of"))
        })
    });
    let index = direct.card_index_of_repo(LINK);
    let card = &later.builds.cards[index];
    assert!(card.installed, "the installed version keeps playing");
    assert_eq!(card.version.as_deref(), Some("v1"));
    assert_eq!(card.offer, None);
    let own = later.builds.own.get(&index).expect("own");
    let choice = own.file_choice.as_ref().expect("the question");
    assert_eq!(choice.title, "Which file of v2?");
    assert_eq!(choice.rows.len(), 1);
    assert_eq!(choice.rows[0].name, "renamed.zip");
}

#[test]
fn which_program_rows_wait_over_a_restart_and_start_the_picked_program() {
    let forge = Forge::start();
    let two = zip(&[("tool.exe", b"MZ tool"), ("game.exe", b"MZ game")]);
    serve(&forge, LINK, "v1", &[served(&forge, "fast.zip", &two)]);
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    drop(add_own(&mut direct, LINK));
    let offered = direct.pump_own("the offer", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    let index = direct.card_index_of_repo(LINK);
    let consent = offered.builds.consents[index].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Id(id.clone()),
        consent,
        false,
    ));
    let waiting = direct.pump_own("which program", LINK, |screen, index| {
        screen
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.program_choice.is_some())
    });
    let index = direct.card_index_of_repo(LINK);
    assert_eq!(
        waiting
            .builds
            .own
            .get(&index)
            .and_then(|own| own.program_choice.clone()),
        Some(vec!["tool.exe".to_owned(), "game.exe".to_owned()])
    );
    assert_eq!(
        waiting.builds.cards[index].offer, None,
        "no INSTALL while it waits"
    );
    assert!(!waiting.builds.cards[index].installed);
    assert!(!waiting.builds.cards[index].can_start());
    // A restart: the pick still waits, without a new download of the archive. The maker is
    // asked for its release list as the card first stands in the new window.
    let asked = forge.asked().len();
    let mut direct = direct.restart();
    direct.door(&forge);
    let after = direct.pump_own("after a restart", LINK, |screen, index| {
        screen
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.program_choice.is_some())
    });
    assert!(
        forge.asked()[asked..]
            .iter()
            .all(|path| !path.contains("/files/")),
        "no archive downloaded after a restart: {:?}",
        &forge.asked()[asked..]
    );
    let index = direct.card_index_of_repo(LINK);
    assert_eq!(
        after
            .builds
            .own
            .get(&index)
            .and_then(|own| own.program_choice.clone()),
        Some(vec!["tool.exe".to_owned(), "game.exe".to_owned()])
    );
    assert!(
        after
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.remove_title == "Remove larp (forge.example/maker)?")
    );
    // The pick completes the install and starts the picked program.
    direct.worker.event(Event::PickOwnProgram(
        BuildRef::Id(id.clone()),
        "game.exe".to_owned(),
    ));
    let installed = direct.pump_own("installed after the pick", LINK, |screen, index| {
        screen.builds.cards[index].installed
    });
    let index = direct.card_index_of_repo(LINK);
    assert!(
        installed
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.program_choice.is_none())
    );
    assert_eq!(
        direct
            .settings()
            .own_builds
            .find_id(&id)
            .expect("entry")
            .program
            .as_deref(),
        Some("game.exe")
    );
    // USE chooses it for Play: the picked program is what starts.
    direct
        .worker
        .event(Event::ChooseBuild(BuildRef::Id(id.clone())));
    drop(direct.pump("chosen", |screen| {
        screen.builds.cards[screen.builds.chosen].id == BuildRef::Id(id.clone())
    }));
    let files = direct
        .worker
        .start_files(&direct.updates, &direct.worker.more, &direct.data())
        .expect("the picked program starts");
    assert_eq!(
        files.build.as_ref().map(|b| b.executable.as_path()),
        Some(std::path::Path::new("game.exe"))
    );
    // The next version with that program asks nothing.
    let next = zip(&[("game.exe", b"MZ game 2"), ("tool.exe", b"MZ tool")]);
    serve_at(
        &forge,
        LINK,
        "v2",
        "2026-12-14T03:38:44Z",
        &[served(&forge, "fast.zip", &next)],
    );
    direct.worker.event(Event::CheckBuilds);
    let offered = direct.pump_own("the update", LINK, |screen, index| {
        screen.builds.cards[index]
            .offer
            .as_ref()
            .is_some_and(|offer| offer.version == "v2")
    });
    let consent = offered.builds.consents[direct.card_index_of_repo(LINK)].clone();
    direct
        .worker
        .event(Event::InstallBuild(BuildRef::Id(id), consent, false));
    let updated = direct.pump_own("updated without asking", LINK, |screen, index| {
        screen.builds.cards[index].version.as_deref() == Some("v2")
    });
    let index = direct.card_index_of_repo(LINK);
    assert!(
        updated
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.program_choice.is_none())
    );
    assert!(updated.builds.cards[index].installed);

    // Fast/bin/larp.exe beside Fast/tool.exe asks nothing: bin/larp.exe is taken.
    let wrapped_link = "https://forge.example/maker/wrapped";
    let wrapped = zip(&[
        ("Fast/bin/larp.exe", b"MZ larp"),
        ("Fast/tool.exe", b"MZ tool"),
    ]);
    serve(
        &forge,
        wrapped_link,
        "v1",
        &[served(&forge, "wrap.zip", &wrapped)],
    );
    drop(add_own(&mut direct, wrapped_link));
    let offered = direct.pump_own("the wrapped offer", wrapped_link, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let wrapped_id = OwnBuild::new(wrapped_link, true).expect("entry").id();
    let index = direct.card_index_of_repo(wrapped_link);
    let consent = offered.builds.consents[index].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Id(wrapped_id),
        consent,
        false,
    ));
    let installed = direct.pump_own("the wrapped install", wrapped_link, |screen, index| {
        screen.builds.cards[index].installed
    });
    let index = direct.card_index_of_repo(wrapped_link);
    assert!(
        installed
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.program_choice.is_none())
    );
}

#[test]
fn removing_an_own_build_takes_its_card_files_and_play_and_its_question_says_so() {
    let forge = Forge::start();
    let zip = larp_zip(b"the fork");
    serve(&forge, LINK, "v1.3.1", &[served(&forge, "fast.zip", &zip)]);
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    drop(add_own(&mut direct, LINK));
    let offered = direct.pump_own("the offer", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    let index = direct.card_index_of_repo(LINK);
    // Never installed: the question says the card goes.
    let own = offered.builds.own.get(&index).expect("own");
    assert_eq!(own.remove_title, "Remove larp (forge.example/maker)?");
    assert_eq!(own.remove_text, "Its card goes.");
    let consent = offered.builds.consents[index].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Id(id.clone()),
        consent,
        false,
    ));
    drop(direct.pump_own("installed", LINK, |screen, index| {
        screen.builds.cards[index].installed
    }));
    direct
        .worker
        .event(Event::ChooseBuild(BuildRef::Id(id.clone())));
    let played = direct.pump("played", |screen| {
        screen.builds.cards[screen.builds.chosen].id == BuildRef::Id(id.clone())
    });
    let index = direct.card_index_of_repo(LINK);
    let own = played.builds.own.get(&index).expect("own");
    assert_eq!(
        own.remove_text,
        "Its files and its card go. Your saves stay. The official larp plays from then on."
    );
    let consent = played.builds.consents[index].clone();
    direct
        .worker
        .event(Event::RemoveBuild(BuildRef::Id(id.clone()), consent));
    let removed = direct.pump("removed", |screen| {
        !screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id(id.clone()))
    });
    assert_eq!(
        removed.builds.chosen, 0,
        "the official larp plays from then on"
    );
    let on_disk = direct.settings();
    assert!(on_disk.own_builds.is_empty());
    assert_eq!(on_disk.build, None);
    let folder = direct.data().join("tools").join(format!(
        "maker-{}",
        builds::Source::of(&builds::larp_build(LINK).expect("the build")).key()
    ));
    assert!(!folder.exists(), "its files are gone");

    // A card never installed, with a host that never answers, can be removed too.
    let quiet = "https://forge.example/maker/quiet";
    direct.worker.event(Event::OpenAddBuild);
    direct.worker.event(Event::AddOwnBuild(quiet.to_owned()));
    direct.worker.event(Event::AnswerAddBuild(true));
    direct.worker.source_door = None;
    let standing =
        direct.pump_own("standing without an answer", quiet, |screen, _| {
            screen.builds.cards.iter().any(|card| {
                card.id == BuildRef::Id(OwnBuild::new(quiet, true).expect("entry").id())
            })
        });
    let quiet_id = OwnBuild::new(quiet, true).expect("entry").id();
    let index = direct.card_index_of_repo(quiet);
    assert_eq!(
        standing
            .builds
            .own
            .get(&index)
            .map(|own| own.remove_text.as_str()),
        Some("Its card goes.")
    );
    let consent = standing.builds.consents[index].clone();
    direct
        .worker
        .event(Event::RemoveBuild(BuildRef::Id(quiet_id.clone()), consent));
    let removed = direct.pump("the quiet card removed", |screen| {
        !screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id(quiet_id.clone()))
    });
    assert_eq!(removed.builds.chosen, 0);
    assert!(direct.settings().own_builds.is_empty());
}

#[test]
fn the_line_beside_play_names_the_played_own_build_and_what_is_missing() {
    let forge = Forge::start();
    let zip = larp_zip(b"the fork");
    serve(&forge, LINK, "v1.3.1", &[served(&forge, "fast.zip", &zip)]);
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    drop(add_own(&mut direct, LINK));
    let offered = direct.pump_own("the offer", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    let index = direct.card_index_of_repo(LINK);
    let consent = offered.builds.consents[index].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Id(id.clone()),
        consent,
        false,
    ));
    drop(direct.pump_own("installed", LINK, |screen, index| {
        screen.builds.cards[index].installed
    }));
    direct
        .worker
        .event(Event::ChooseBuild(BuildRef::Id(id.clone())));
    drop(direct.pump("played", |screen| {
        screen.builds.cards[screen.builds.chosen].id == BuildRef::Id(id.clone())
    }));
    let data = direct.data();
    let sentence = |direct: &Direct| -> String {
        match direct
            .worker
            .start_files(&direct.updates, &direct.worker.more, &data)
        {
            Ok(_) => "ok".to_owned(),
            Err(error) => direct.worker.start_sentence(&error, None),
        }
    };
    assert_eq!(sentence(&direct), "ok");
    // Without its yes: the quoted sentence.
    let mut without_yes = direct.worker.more.clone();
    without_yes.own_builds = Direct::entry_with(LINK, false, Some("bin/larp.exe"));
    direct.worker.more = without_yes;
    assert_eq!(
        sentence(&direct),
        "larp (forge.example/maker) isn't confirmed yet. Confirm it on Builds."
    );
    // Without its program: not installed, named.
    let mut without_program = direct.worker.more.clone();
    without_program.own_builds = Direct::entry_with(LINK, true, None);
    direct.worker.more = without_program;
    assert_eq!(
        sentence(&direct),
        "larp (forge.example/maker) isn't installed. Install it on the Builds page, or pick another build."
    );
    // With a missing file: files missing, named.
    let mut whole = direct.worker.more.clone();
    whole.own_builds = Direct::entry_with(LINK, true, Some("bin/larp.exe"));
    direct.worker.more = whole;
    let slot = data
        .join("tools")
        .join(format!(
            "maker-{}",
            builds::Source::of(&builds::larp_build(LINK).expect("the build")).key()
        ))
        .join("v1.3.1")
        .join("files/bin/larp.exe");
    fs::remove_file(&slot).expect("remove the program");
    assert_eq!(
        sentence(&direct),
        "larp (forge.example/maker)'s files are missing or changed. Repair it on the Builds page."
    );
    // Dropped by the list, it cannot be repaired: the list's text.
    let dropped = json!([{
        "kind": "build", "id": "fork", "repository": LINK, "reason": "discontinued",
        "text": "Its maker stopped.",
    }]);
    direct.updates = updates_dropping(&direct.folders.config, vec![], dropped);
    direct.worker.updates = Some(Arc::clone(&direct.updates));
    assert_eq!(
        sentence(&direct),
        "larp (forge.example/maker): Its maker stopped."
    );
}

impl Direct {
    fn entry_with(link: &str, confirmed: bool, program: Option<&str>) -> builds::OwnBuilds {
        let mut list = builds::OwnBuilds::default();
        let id = OwnBuild::new(link, confirmed).expect("entry").id();
        list.add(link, confirmed);
        list.set_rule(&id, FileRule::Larp);
        if let Some(program) = program {
            list.set_program(&id, program);
        }
        list
    }
}

#[test]
fn the_refresh_check_asks_own_builds_installed_or_not_and_no_release_leaves_a_reason() {
    let forge = Forge::start();
    forge.put(&releases_path(LINK), Answer::Body(json!([]).to_string()));
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    direct.worker.event(Event::OpenAddBuild);
    direct.worker.event(Event::AddOwnBuild(LINK.to_owned()));
    direct.worker.event(Event::AnswerAddBuild(true));
    let reason = direct.pump_own("no release yet", LINK, |screen, index| {
        screen.builds.cards[index].problem.as_deref() == Some("No finished release yet.")
    });
    let index = direct.card_index_of_repo(LINK);
    assert!(!reason.builds.cards[index].gray, "the card stands");
    assert_eq!(reason.builds.cards[index].offer, None);
    // The refresh glyph is there for an own build.
    assert!(
        reason
            .builds
            .cards
            .iter()
            .any(|card| card.source == BuildSource::Own)
    );
    // The check asks every own build's maker again, installed or not.
    let asked = forge.asked().len();
    forge.put(
        &releases_path(LINK),
        Answer::Body(release_list(
            "v1",
            &[served(&forge, "fast.zip", &larp_zip(b"x"))],
        )),
    );
    direct.worker.event(Event::CheckBuilds);
    let offered = direct.pump_own("the release now", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    assert!(forge.asked().len() > asked);
    assert!(
        offered
            .builds
            .cards
            .iter()
            .any(|card| card.source == BuildSource::Own)
    );
}

#[test]
fn own_builds_stand_after_the_listed_ones_that_fit_in_the_order_added() {
    let forge = Forge::start();
    let links = [
        "https://forge.example/maker/larp",
        "https://first.example/owner/larp",
        "https://second.example/other/larp",
    ];
    for link in links {
        serve(
            &forge,
            link,
            "v1",
            &[served(&forge, "a.zip", &larp_zip(b"a"))],
        );
    }
    let listed = json!({
        "id": "fast",
        "name": "Fast",
        "line": "A fork.",
        "repository": "https://forge.example/maker/listed",
        "executable": "bin/run.exe",
        "systems": ["linux"],
        "makers": [],
        "not_makers": [],
    });
    let mut direct = Direct::start(vec![listed]);
    direct.door(&forge);
    for link in links {
        drop(add_own(&mut direct, link));
    }
    let screen = direct.pump("three own cards", |screen| {
        screen
            .builds
            .cards
            .iter()
            .filter(|card| card.source == BuildSource::Own)
            .count()
            == 3
    });
    let kinds: Vec<BuildSource> = screen.builds.cards.iter().map(|card| card.source).collect();
    assert_eq!(
        kinds,
        [
            BuildSource::Official,
            BuildSource::Maker,
            BuildSource::Own,
            BuildSource::Own,
            BuildSource::Own,
        ]
    );
    let own: Vec<&crate::ui::screen::BuildCard> = screen
        .builds
        .cards
        .iter()
        .filter(|card| card.source == BuildSource::Own)
        .collect();
    assert_eq!(
        own.iter()
            .map(|card| card.line.as_str())
            .collect::<Vec<_>>(),
        [
            "forge.example/maker",
            "first.example/owner",
            "second.example/other"
        ]
    );
    for card in &own {
        assert_eq!(card.name, "larp");
    }
    // Two builds of one name are told apart by their one-line form.
    let label = |link: &str| OwnBuild::new(link, true).expect("entry").label();
    assert_eq!(label(links[0]), "larp (forge.example/maker)");
    assert_ne!(label(links[0]), label(links[1]));
}

/// An own build asked before the system check knows the card is asked again once it does,
/// without a press, and a file the person already picked stays the pick.
#[test]
fn an_own_build_looks_again_once_the_card_is_known_and_keeps_its_picked_file() {
    let forge = Forge::start();
    let first = zip(&[("tool.exe", b"MZ tool")]);
    let second = zip(&[("game.exe", b"MZ game")]);
    serve(
        &forge,
        LINK,
        "v1",
        &[
            served(&forge, "first.zip", &first),
            served(&forge, "second.zip", &second),
        ],
    );
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    drop(add_own(&mut direct, LINK));
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    let index = direct.own_card_index(LINK);
    let before = direct.show();
    assert!(before.builds.cards[index].offer.is_none());
    let asked_before = forge.asked().len();
    // The person picks a file: the pick is kept as its rule.
    direct.worker.event(Event::PickOwnFile(
        BuildRef::Id(id.clone()),
        "second.zip".to_owned(),
    ));
    let picked = direct.pump_own("the file picked", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let index = direct.card_index_of_repo(LINK);
    assert!(
        picked
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.file_choice.is_none())
    );
    let rule = direct
        .settings()
        .own_builds
        .find_id(&id)
        .expect("entry")
        .file_rule
        .clone();
    assert_eq!(rule, Some(FileRule::Name("second.zip".into())));
    assert!(forge.asked().len() >= asked_before);
    let asked_before_check = forge.asked().len();
    // The system check names the card: the own build is asked again without a press.
    direct.worker.checked(
        Report {
            cards: Vec::new(),
            card: Some(Card {
                name: "A graphics card".to_owned(),
                maker: Maker::Nvidia,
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
            }),
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        },
        None,
    );
    let relooked = direct.pump_own("asked again once the card is known", LINK, |_, _| {
        forge.asked().len() > asked_before_check
    });
    let index = direct.card_index_of_repo(LINK);
    assert_eq!(
        relooked.builds.cards[index]
            .offer
            .as_ref()
            .map(|offer| offer.version.as_str()),
        Some("v1")
    );
    assert!(
        relooked
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.file_choice.is_none())
    );
    let rule = direct
        .settings()
        .own_builds
        .find_id(&id)
        .expect("entry")
        .file_rule
        .clone();
    assert_eq!(
        rule,
        Some(FileRule::Name("second.zip".into())),
        "the pick the person made stays"
    );
}

fn maker_folder_of(direct: &Direct) -> std::path::PathBuf {
    fs::read_dir(direct.data().join("tools"))
        .expect("tools")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("maker-"))
        })
        .expect("the maker folder")
}

fn strip_program(record: &std::path::Path) {
    let mut value: Value = serde_json::from_slice(&fs::read(record).expect("read")).expect("json");
    let fields = value.as_object_mut().expect("fields");
    fields.remove("program");
    fields.remove("file");
    fields.remove("mark");
    fs::write(record, value.to_string()).expect("write");
}

/// Installs the own build `LINK` from one program, lets `change` make the record and settings as
/// a kill left them, saves the settings and opens a fresh window on them; `readd` clears the
/// entry and adds the link again through the box. Then USE picks the build and the start's
/// version is returned.
fn use_after(
    what: &str,
    change: impl Fn(&std::path::Path, &mut Settings),
    readd: bool,
) -> Result<String, String> {
    let forge = Forge::start();
    let bytes = larp_zip(b"the fork");
    serve(
        &forge,
        LINK,
        "v1.3.1",
        &[served(&forge, "fast.zip", &bytes)],
    );
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    drop(add_own(&mut direct, LINK));
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    let consent = direct.worker.screen.builds.consents[direct.own_card_index(LINK)].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Id(id.clone()),
        consent,
        false,
    ));
    drop(direct.pump_own("installed", LINK, |screen, index| {
        screen.builds.cards[index].installed
    }));
    let record = maker_folder_of(&direct).join(".installed.json");
    let mut settings = direct.settings();
    change(&record, &mut settings);
    let folders = direct.folders.clone();
    let Direct {
        worker,
        messages,
        updates,
        folders: _,
        root,
    } = direct;
    drop(worker);
    drop(messages);
    settings.save(&folders.config).expect("save");
    let mut direct = Direct::open(root, folders, updates);
    direct.door(&forge);
    if readd {
        direct.worker.event(Event::OpenAddBuild);
        direct.worker.event(Event::AddOwnBuild(LINK.to_owned()));
        direct.worker.event(Event::AnswerAddBuild(true));
    }
    let seen = direct.pump_own("seen", LINK, |screen, index| {
        screen.builds.cards[index].installed
    });
    let index = direct.own_card_index(LINK);
    let consent = seen.builds.consents[index].clone();
    if seen.builds.cards[index].ask_first {
        direct
            .worker
            .event(Event::ConfirmOwnBuild(BuildRef::Id(id.clone()), consent));
    } else {
        direct
            .worker
            .event(Event::ChooseBuild(BuildRef::Id(id.clone())));
    }
    drop(direct.show());
    assert_eq!(
        direct.settings().build.as_deref(),
        Some(id.as_str()),
        "{what}: USE chose it"
    );
    let data = direct.data();
    direct
        .worker
        .start_files(&direct.updates, &direct.worker.more, &data)
        .map(|files| files.build.map_or_default(|build| build.version))
        .map_err(|error| error.to_string())
}

#[test]
fn an_installed_own_build_starts_after_a_kill_or_a_link_added_again() {
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    // Killed after the install's record, before the settings kept the program.
    let ended = use_after(
        "killed",
        |_, settings| {
            let rule = settings
                .own_builds
                .find_id(&id)
                .and_then(|entry| entry.file_rule.clone());
            settings.own_builds = builds::OwnBuilds::default();
            settings.own_builds.add(LINK, true);
            if let Some(rule) = rule {
                settings.own_builds.set_rule(&id, rule);
            }
        },
        false,
    );
    assert_eq!(ended, Ok("v1.3.1".to_owned()));

    // The larp of 0.1.0's link, whose link the person had cleared; the same link added again.
    let ended = use_after(
        "added again",
        |record, settings| {
            strip_program(record);
            settings.own_builds = builds::OwnBuilds::default();
        },
        true,
    );
    assert_eq!(ended, Ok("v1.3.1".to_owned()));

    // An entry whose program was picked for a waiting version keeps it beside the old record.
    let forge = Forge::start();
    let bytes = larp_zip(b"the fork");
    serve(
        &forge,
        LINK,
        "v1.3.1",
        &[served(&forge, "fast.zip", &bytes)],
    );
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    drop(add_own(&mut direct, LINK));
    let offered = direct.pump_own("the offer", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let consent = offered.builds.consents[direct.own_card_index(LINK)].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Id(id.clone()),
        consent,
        false,
    ));
    drop(direct.pump_own("installed", LINK, |screen, index| {
        screen.builds.cards[index].installed
    }));
    let two = zip(&[("alpha.exe", b"MZ a"), ("beta.exe", b"MZ b")]);
    serve_at(
        &forge,
        LINK,
        "v2",
        "2026-12-14T03:38:44Z",
        &[served(&forge, "fast.zip", &two)],
    );
    direct.worker.event(Event::CheckBuilds);
    let update = direct.pump_own("the update offer", LINK, |screen, index| {
        screen.builds.cards[index]
            .offer
            .as_ref()
            .is_some_and(|offer| offer.version == "v2")
    });
    let consent = update.builds.consents[direct.own_card_index(LINK)].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Id(id.clone()),
        consent,
        false,
    ));
    drop(direct.pump_own("which program", LINK, |screen, index| {
        screen
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.program_choice.is_some())
    }));
    let mut settings = direct.settings();
    assert!(settings.own_builds.set_program(&id, "alpha.exe"));
    settings.save(&direct.folders.config).expect("save");
    let mut direct = direct.restart();
    direct.door(&forge);
    let waiting = direct.pump_own("the waiting pick after a restart", LINK, |screen, index| {
        screen
            .builds
            .own
            .get(&index)
            .is_some_and(|own| own.program_choice.is_some())
    });
    let at = direct.own_card_index(LINK);
    assert_eq!(
        waiting
            .builds
            .own
            .get(&at)
            .and_then(|own| own.program_choice.clone()),
        Some(vec!["alpha.exe".to_owned(), "beta.exe".to_owned()])
    );
    assert_eq!(
        direct
            .settings()
            .own_builds
            .find_id(&id)
            .and_then(|entry| entry.program.clone()),
        Some("alpha.exe".to_owned()),
        "the waiting pick keeps its program"
    );
}

#[test]
fn a_late_answer_does_not_replace_the_picked_file_and_asks_again() {
    let forge = Forge::start();
    let bytes = larp_zip(b"the fork");
    serve(
        &forge,
        LINK,
        "v1",
        &[
            served(&forge, "fast.zip", &bytes),
            served(&forge, "other-windows-FULL.zip", &larp_zip(b"another fork")),
        ],
    );
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    drop(add_own(&mut direct, LINK));
    let entry = OwnBuild::new(LINK, true).expect("entry");
    let (id, build) = (entry.id(), entry.build().expect("a build"));
    for (what, system, maker) in [
        (
            "the same question",
            crate::engine::list::System::Linux,
            None,
        ),
        (
            "the card known by now",
            crate::engine::list::System::Windows,
            Some(crate::engine::list::CardMaker::Nvidia),
        ),
    ] {
        let late = builds::own_lookup_with(
            &forge.pace(),
            &build,
            None,
            system,
            maker,
            &fetch::Cancel::default(),
        );
        let stamp = direct.worker.stamp(&id);
        direct.worker.event(Event::PickOwnFile(
            BuildRef::Id(id.clone()),
            "fast.zip".to_owned(),
        ));
        let picked = direct.show();
        let at = direct.own_card_index(LINK);
        let size = |screen: &Screen, at: usize| {
            screen.builds.cards[at]
                .offer
                .as_ref()
                .map(|offer| offer.size)
        };
        let before = size(&picked, at);
        assert_eq!(
            before,
            Some(bytes.len() as u64),
            "{what}: fast.zip is offered"
        );
        assert!(
            picked
                .builds
                .own
                .get(&at)
                .is_some_and(|own| own.file_choice.is_none())
        );
        let asked = forge.asked().len();
        direct
            .worker
            .own_looked(&id, LINK, &builds::Source::of(&build), None, stamp, late);
        let after = direct.show();
        assert_eq!(
            direct
                .settings()
                .own_builds
                .find_id(&id)
                .and_then(|entry| entry.file_rule.clone()),
            Some(FileRule::Name("fast.zip".into())),
            "{what}: the picked rule stays"
        );
        assert_eq!(size(&after, at), before, "{what}: the offered file stays");
        assert!(
            after
                .builds
                .own
                .get(&at)
                .is_some_and(|own| own.file_choice.is_none())
        );
        let end = Instant::now() + WAIT;
        while forge.asked().len() == asked && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            forge.asked().len() > asked,
            "{what}: the look-up is asked again"
        );
    }
}

#[test]
fn nothing_is_downloaded_chosen_or_started_without_the_yes_of_this_card() {
    let forge = Forge::start();
    let bytes = larp_zip(b"the fork");
    serve(&forge, LINK, "v1", &[served(&forge, "fast.zip", &bytes)]);
    let other = "https://forge.example/other/larp";
    serve(&forge, other, "v1", &[served(&forge, "other.zip", &bytes)]);
    let mut direct = Direct::start(vec![]);
    direct.door(&forge);
    let mut settings = direct.settings();
    settings.own_builds.add(LINK, false);
    settings.own_builds.add(other, false);
    settings.save(&direct.folders.config).expect("save");
    let Direct {
        worker,
        messages,
        updates,
        folders,
        root,
    } = direct;
    drop(worker);
    drop(messages);
    let mut direct = Direct::open(root, folders, updates);
    direct.door(&forge);
    drop(direct.pump_own("offered", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    }));
    let screen = direct.pump_own("offered", other, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let id = |link: &str| BuildRef::Id(OwnBuild::new(link, true).expect("entry").id());
    let consent = |direct: &Direct, link: &str| {
        direct.worker.screen.builds.consents[direct.own_card_index(link)].clone()
    };
    let (mine, theirs) = (consent(&direct, LINK), consent(&direct, other));
    assert_ne!(mine, theirs);
    assert!(screen.builds.cards[direct.own_card_index(LINK)].ask_first);
    for event in [
        Event::InstallBuild(id(LINK), mine.clone(), false),
        Event::InstallBuild(id(LINK), theirs.clone(), true),
        Event::InstallBuild(id(LINK), String::new(), true),
        Event::ConfirmOwnBuild(id(LINK), theirs),
        Event::ChooseBuild(id(LINK)),
        Event::PickOwnProgram(id(LINK), "bin/larp.exe".to_owned()),
    ] {
        direct.worker.event(event);
        direct.show();
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        forge.asked().iter().all(|path| !path.contains("/files/")),
        "{:?}",
        forge.asked()
    );
    assert_eq!(direct.settings().build, None);
    assert!(
        direct
            .settings()
            .own_builds
            .iter()
            .all(|entry| !entry.confirmed)
    );
    // The pick found no version that waits, and says so.
    drop(direct.pump_own("the pick refused", LINK, |screen, index| {
        screen.builds.cards[index].problem.is_some() && screen.builds.cards[index].work.is_none()
    }));
    // A second window on the same folders: its settings are not its own.
    let (sender, _messages) = mpsc::channel();
    let parts = build_parts(
        direct.root.path(),
        direct.folders.clone(),
        Arc::clone(&direct.updates),
    );
    let mut second = Worker::new(parts, Box::new(|_| {}), sender);
    second.open_state();
    second.source_door = Some(SourceDoor {
        pace: forge.pace(),
        conduct: forge.conduct(),
    });
    second.look_at_builds();
    second.show();
    assert!(second.state.is_none(), "the second window is locked");
    let asked = forge.asked().len();
    let at = second
        .screen
        .builds
        .cards
        .iter()
        .position(|card| card.id == id(LINK))
        .expect("its card");
    let token = second.screen.builds.consents[at].clone();
    for event in [
        Event::OpenAddBuild,
        Event::AddOwnBuild("https://forge.example/third/larp".to_owned()),
        Event::AnswerAddBuild(true),
        Event::InstallBuild(id(LINK), token.clone(), true),
        Event::ConfirmOwnBuild(id(LINK), token),
        Event::CheckBuilds,
    ] {
        second.event(event);
        second.show();
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(forge.asked().len(), asked, "{:?}", forge.asked());
    assert_eq!(second.more.own_builds.iter().count(), 2);
    assert!(second.more.own_builds.iter().all(|entry| !entry.confirmed));
    // The yes of its own card downloads exactly its file.
    direct
        .worker
        .event(Event::InstallBuild(id(LINK), mine, true));
    drop(direct.pump_own("installed", LINK, |screen, index| {
        screen.builds.cards[index].installed
    }));
    let files: Vec<String> = forge
        .asked()
        .into_iter()
        .filter(|path| path.contains("/files/"))
        .collect();
    assert_eq!(files, ["/files/fast.zip"]);
    let yes: Vec<bool> = direct
        .settings()
        .own_builds
        .iter()
        .map(|entry| entry.confirmed)
        .collect();
    assert_eq!(yes, [true, false]);
}

/// Gives `worker` the answer to the look it asked for.
fn builds_looked(worker: &mut Worker, messages: &mpsc::Receiver<Message>) {
    let end = Instant::now() + WAIT;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        match messages.recv_timeout(left).expect("a look") {
            Message::BuildsSeen(look, seen) if look == worker.shelf.looks => {
                worker.builds_seen(look, seen);
                return;
            }
            _ => {}
        }
    }
}

/// Installs the own build `LINK` beside `extra_builds` and gives the window and its id.
fn installed_own(forge: &Forge, extra_builds: Vec<Value>) -> (Direct, String) {
    let bytes = larp_zip(b"the fork");
    serve(forge, LINK, "v1.3.1", &[served(forge, "fast.zip", &bytes)]);
    let mut direct = Direct::start(extra_builds);
    direct.door(forge);
    drop(add_own(&mut direct, LINK));
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    let offered = direct.pump_own("the offer", LINK, |screen, index| {
        screen.builds.cards[index].offer.is_some()
    });
    let consent = offered.builds.consents[direct.own_card_index(LINK)].clone();
    direct.worker.event(Event::InstallBuild(
        BuildRef::Id(id.clone()),
        consent,
        false,
    ));
    drop(direct.pump_own("installed", LINK, |screen, index| {
        screen.builds.cards[index].installed
    }));
    (direct, id)
}

fn listed_build() -> Value {
    json!({
        "id": "fast",
        "name": "Fast",
        "line": "A fork.",
        "repository": "https://forge.example/maker/listed",
        "executable": "bin/run.exe",
        "systems": ["linux"],
        "makers": [],
        "not_makers": [],
    })
}

/// Installs the listed build `id` of `forge` into `direct`'s data folder, keeps the warning's
/// answer for its source and lets the window see it; gives its id.
fn install_listed(direct: &mut Direct, forge: &Forge, id: &str) -> String {
    let build = direct.worker.listed(id).expect("the listed build");
    let archive = zip(&[("bin/run.exe", b"MZ run")]);
    forge.put("/files/run.zip", Answer::File(archive.clone()));
    let source = builds::Source::of(&build);
    let release = builds::Release {
        version: "v1".to_owned(),
        published: 0,
        fraction: String::new(),
        asset: "run.zip".to_owned(),
        size: archive.len() as u64,
        source: source.key(),
        download: fetch::Download::Single(forge.address("/files/run.zip")),
        sums: None,
        archive: fetch::Archive::Zip,
    };
    builds::install_with(
        &forge.conduct(),
        &direct.data(),
        &build,
        &release,
        &fetch::Cancel::default(),
        &mut |_| {},
    )
    .expect("the listed build installed");
    direct
        .worker
        .more
        .warned_sources
        .insert(build.id.clone(), source);
    direct.worker.save();
    direct.worker.look_at_builds();
    drop(direct.pump("the listed build installed", |screen| {
        screen
            .builds
            .cards
            .iter()
            .any(|card| card.id == BuildRef::Id(build.id.clone()) && card.installed)
    }));
    build.id
}

/// Opens a second window while the first holds the folders, so the second waits for the
/// settings: the first window chose `first` ("none", "own" or "listed") or removed the own build
/// after the locked window pressed `press` ("official", "own" or "listed"). Gives whether the
/// pressed card could start, and what is chosen once the settings open.
fn locked_window_choice(first: &str, removed: bool, press: &str) -> (bool, Option<String>) {
    let forge = Forge::start();
    let listed = first == "listed" || press == "listed";
    let extra = if listed {
        vec![listed_build()]
    } else {
        Vec::new()
    };
    let (mut direct, id) = installed_own(&forge, extra);
    let listed_id = listed.then(|| install_listed(&mut direct, &forge, "fast"));
    match first {
        "own" => {
            direct
                .worker
                .event(Event::ChooseBuild(BuildRef::Id(id.clone())));
            assert_eq!(direct.settings().build, Some(id.clone()));
        }
        "listed" => {
            let listed_id = listed_id.clone().expect("the listed build");
            direct
                .worker
                .event(Event::ChooseBuild(BuildRef::Id(listed_id.clone())));
            assert_eq!(direct.settings().build, Some(listed_id));
        }
        _ => {}
    }
    let (sender, messages) = mpsc::channel();
    let parts = build_parts(
        direct.root.path(),
        direct.folders.clone(),
        Arc::clone(&direct.updates),
    );
    let mut second = Worker::new(parts, Box::new(|_| {}), sender);
    second.open_state();
    let saved = second.more.own_builds.clone();
    let mut bare = builds::OwnBuilds::default();
    assert!(bare.add(LINK, true).is_some(), "an entry to strip");
    second.more.own_builds = bare.clone();
    second.source_door = Some(SourceDoor {
        pace: forge.pace(),
        conduct: forge.conduct(),
    });
    second.look_at_builds();
    builds_looked(&mut second, &messages);
    assert_eq!(
        second.more.own_builds, bare,
        "a locked window keeps no program"
    );
    assert!(!second.touched, "a locked window writes nothing");
    second.more.own_builds = saved;
    second.show();
    assert!(second.state.is_none(), "locked");
    let wanted = match press {
        "official" => BuildRef::Official,
        "listed" => BuildRef::Id(listed_id.expect("the listed build")),
        _ => BuildRef::Id(id.clone()),
    };
    let live = second
        .screen
        .builds
        .cards
        .iter()
        .find(|card| card.id == wanted)
        .is_some_and(crate::ui::screen::BuildCard::can_start);
    second.event(Event::ChooseBuild(wanted.clone()));
    second.show();
    let shown = &second.screen.builds;
    assert_eq!(
        shown.cards.get(shown.chosen).map(|card| card.id.clone()),
        Some(wanted),
        "the press shows at once"
    );
    if removed {
        direct.worker.own_removed(&id);
    }
    let Direct {
        worker,
        messages: _messages,
        updates: _updates,
        folders,
        root: _root,
    } = direct;
    drop(worker);
    second.open_state();
    assert!(second.state.is_some(), "open now");
    let settings = Settings::load(&folders.config).settings;
    if removed {
        assert!(
            settings.own_builds.find_id(&id).is_none(),
            "the removed build stays gone"
        );
    } else {
        assert!(settings.own_builds.find_id(&id).is_some_and(
            |entry| entry.confirmed && entry.program.as_deref() == Some("bin/larp.exe")
        ));
    }
    (live, settings.build)
}

#[test]
fn the_official_larp_chosen_in_a_locked_window_is_chosen_once_it_opens() {
    assert_eq!(
        locked_window_choice("own", false, "official"),
        (true, None),
        "the official larp"
    );
}

#[test]
fn an_own_build_chosen_in_a_locked_window_is_chosen_once_it_opens() {
    let id = OwnBuild::new(LINK, true).expect("entry").id();
    assert_eq!(
        locked_window_choice("none", false, "own"),
        (true, Some(id)),
        "an own build"
    );
}

#[test]
fn a_listed_build_chosen_in_a_locked_window_is_chosen_once_it_opens() {
    assert_eq!(
        locked_window_choice("none", false, "listed"),
        (true, Some("fast".to_owned())),
        "a listed build"
    );
}

#[test]
fn a_removed_own_build_chosen_in_a_locked_window_leaves_the_file_choice_standing() {
    assert_eq!(
        locked_window_choice("listed", true, "own"),
        (true, Some("fast".to_owned())),
        "the file's listed choice stands"
    );
}
