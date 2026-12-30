//! The same inert install through Play and through the command's own preparation path.

#[path = "../common/mod_view.rs"]
mod mod_view;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use sixstar::engine::builds::Source;
use sixstar::engine::fetch::Cancel;
use sixstar::engine::hardware::{Maker, Needs, Problem, Report, Sandbox};
use sixstar::engine::launch::{self, Isolation, Start};
use sixstar::engine::list::Lists;
use sixstar::engine::mods::{self, Store};
use sixstar::engine::setup;
use sixstar::engine::state::{Folders, Settings, State};
use sixstar::engine::update::Updates;
use sixstar::engine::watch::Person;
use sixstar::ui::{
    BuildRef, Event, Launcher, ModAction, ModCard, Page, Parts, Portal, Screen, Stage, StartGame,
};

use super::fixture::{BUILT_IN, Fixture, win};
use super::tests::{card, report};
use super::{Changes, Planned, choose, finish_plan};
use mod_view::executable;

/// Plans a start as [`super::plan`] does, with the supplied list, sandbox trial and check.
fn plan_on(
    play: bool,
    bench: Option<&Changes>,
    folders: &Folders,
    open: impl FnOnce(&Path) -> Lists,
    home: impl FnOnce() -> Option<PathBuf>,
    trial: impl FnOnce() -> Sandbox,
    ask: impl FnOnce(&Needs) -> Report,
) -> Result<Planned, String> {
    let chosen = choose(
        folders,
        bench,
        home(),
        open,
        trial,
        ask,
        Updates::start_with_hosts,
    )?;
    finish_plan(play, bench, chosen)
}

fn folders(fixture: &Fixture) -> Folders {
    Folders {
        config: fixture.path("home/.config/sixstar"),
        data: fixture.data(),
    }
}

fn installed() -> Fixture {
    let fixture = Fixture::new();
    fixture.set_up("exit 91");
    let mut settings = Settings::default();
    settings.game_folder = Some(fixture.path("disk/Game Folder"));
    settings.game_exe = Some(fixture.path("disk/Game Folder/game.exe"));
    settings.sandbox_off = true;
    settings.daily_update_check = false;
    fixture.write_settings(&settings);
    let path = fixture.path("beam.asi");
    fs::write(&path, b"light").expect("write the inert library");
    let mut state = State::open(folders(&fixture)).expect("open the settings");
    let data = state.judge().expect("claim the data folder");
    mods::inspect(&path)
        .expect("inspect the library")
        .import(&data, &Cancel::default())
        .expect("confirm the library");
    fs::rename(path, fixture.path("moved")).expect("move the source away");
    fixture
}

const BUILDS: [(&str, &str); 2] = [("plane", "sun.exe"), ("prism", "bin/moon.exe")];

fn offers(config: &Path) -> Lists {
    let mut list: serde_json::Value = serde_json::from_str(BUILT_IN).expect("the list");
    list["builds"] = BUILDS
        .map(|(id, exe)| {
            serde_json::json!({
                "id": id, "name": id, "line": "Test build",
                "repository": format!("https://forge.example/test/{id}"),
                "executable": exe, "systems": ["linux"], "makers": [], "not_makers": []
            })
        })
        .into();
    let builtin = Lists::open(config);
    Lists::open_from(config, builtin.trusted_key(), &list.to_string()).expect("the test offers")
}

/// The source each test build comes from, by its id.
fn sources(config: &Path) -> BTreeMap<String, Source> {
    let lists = offers(config);
    let builds = lists.current().builds.iter();
    builds
        .map(|build| (build.id.clone(), Source::of(build)))
        .collect()
}

/// Installs both, each from the source the person agreed to.
fn install_builds(fixture: &Fixture) {
    let config = folders(fixture).config;
    let sources = sources(&config);
    for (id, exe) in BUILDS {
        let source = &sources[id];
        let tool = format!("maker-{}", source.key());
        let package = serde_json::json!({"sha256": "0".repeat(64)});
        let version = fixture.version(&tool, "1", &package, &serde_json::json!("Zip"));
        let path = version.join("files").join(exe);
        fs::create_dir_all(path.parent().expect("the release")).expect("create the layout");
        fs::write(path, b"MZ").expect("inert executable");
        let record = serde_json::json!({
            "source": source, "version": "1", "published": 1, "fraction": "",
            "alternate": false, "sha256": "0".repeat(64),
        });
        fs::write(
            version.with_file_name(".installed.json"),
            record.to_string(),
        )
        .expect("the chosen build's record");
    }
    let mut settings = Settings::load(&config).settings;
    settings.warned_sources = sources;
    settings.save(&config).expect("keep the consent");
}

/// The executable the start folder of a test build holds.
fn prepared(fixture: &Fixture, id: &str, exe: &str) -> PathBuf {
    let key = sources(&folders(fixture).config)[id].key();
    fixture.path(&format!("data/tools/.setup/makers/{key}/1/{exe}"))
}

fn assert_view(start: &Start, enabled: bool) {
    let exe = executable(start);
    assert_eq!(fs::read(&exe).expect("the selected executable"), b"MZ");
    let cache = match exe.file_name().and_then(|name| name.to_str()) {
        Some("larp.exe") => "game/cache/larp",
        Some("sun.exe") => "game/cache/build-706c616e65",
        Some("moon.exe") => "game/cache/build-707269736d",
        other => panic!("no build of these tests starts {other:?}"),
    };
    for (key, path) in [("LARP_DATA_DIR", "game/data"), ("LARP_CACHE_DIR", cache)] {
        assert_eq!(
            start.variables[std::ffi::OsStr::new(key)],
            std::ffi::OsString::from(win(&start.data_folder.join(path)))
        );
    }
    let game = start.data_folder.join("game");
    let tools = start.data_folder.join("tools");
    let original = start.data_folder.with_file_name("disk").join("Game Folder");
    for (key, expected) in [
        ("PRESSURE_VESSEL_FILESYSTEMS_RO", [&tools, &original]),
        ("PRESSURE_VESSEL_FILESYSTEMS_RW", [&game, &start.log]),
    ] {
        let paths = std::env::split_paths(&start.variables[std::ffi::OsStr::new(key)]);
        assert_eq!(paths.collect::<Vec<_>>(), expected.map(PathBuf::clone));
    }
    if let Isolation::Sandbox(fence) = &start.isolation {
        assert_eq!(fence.read_only, [tools, original]);
        assert_eq!(fence.game, game);
        assert_eq!(
            fence.extra,
            [sixstar::engine::sandbox::ExtraFolder {
                path: start.log.clone(),
                writable: true,
            }]
        );
    }
    let folder = exe.with_file_name("mods");
    let files: Vec<_> = fs::read_dir(&folder)
        .expect("list the loading view")
        .map(|entry| {
            let file = entry.expect("one directory entry");
            (
                file.file_name(),
                fs::read(file.path()).expect("the payload"),
            )
        })
        .collect();
    if enabled {
        assert_eq!(files, [("beam.asi".into(), b"light".to_vec())]);
    } else {
        assert_eq!(files, []);
    }
}

#[test]
fn command_prepares_the_effective_mod_view_after_both_toggles() {
    let fixture = installed();
    let refused = plan_on(
        true,
        None,
        &folders(&fixture),
        Lists::open,
        || Some(fixture.path("home")),
        || panic!("sandbox is off"),
        |_| report(vec![Problem::NoGraphicsCard]),
    );
    assert!(matches!(refused, Err(why) if why.contains("cannot start")));
    install_builds(&fixture);
    let prepare = |sandbox: bool| {
        plan_on(
            true,
            None,
            &folders(&fixture),
            offers,
            || Some(fixture.path("home")),
            || {
                assert!(sandbox);
                sixstar::engine::hardware::Sandbox::Works
            },
            |needs| {
                assert_eq!(needs.data_folder, fixture.data());
                let mut facts = report(Vec::new());
                facts.card = Some(card("Test card", Maker::Amd, 16384));
                facts.memory = Some(32 << 30);
                facts.wayland = sandbox.then(|| fixture.wayland());
                facts
            },
        )
        .expect("the real preparation with a supplied card")
    };
    let first = prepare(false);
    assert!(first.record);
    assert_eq!(first.start.isolation, Isolation::None);
    assert_view(&first.start, true);
    let path = executable(&first.start);
    drop(first);
    let config = folders(&fixture).config;
    let mut settings = Settings::load(&config).settings;
    settings.sandbox_off = false;
    settings.save(&config).unwrap();
    for enabled in [true, false, true] {
        {
            let mut state = State::open(folders(&fixture)).unwrap();
            let data = state.judge().unwrap();
            let store = Store::read(data.path()).unwrap();
            let [item] = store.installed() else {
                panic!("the installed copy")
            };
            mods::set_enabled(&data, item, enabled).unwrap();
            assert_eq!(
                fs::read(item.folder(&data).join("beam.asi")).unwrap(),
                b"light"
            );
        }
        let planned = prepare(true);
        assert!(matches!(planned.start.isolation, Isolation::Sandbox(_)));
        assert_eq!(executable(&planned.start), path);
        assert_view(&planned.start, enabled);
        drop(planned);
        for (id, exe) in BUILDS {
            settings.build = Some(id.into());
            settings.save(&config).unwrap();
            let chosen = prepare(true);
            assert!(matches!(chosen.start.isolation, Isolation::Sandbox(_)));
            assert!(chosen.build);
            assert_eq!(executable(&chosen.start), prepared(&fixture, id, exe));
            assert_view(&chosen.start, enabled);
        }
        settings.build = None;
        settings.save(&config).unwrap();
    }
    assert_eq!(
        fs::read(fixture.path("disk/Game Folder/game.exe")).unwrap(),
        b"MZ"
    );
}

fn observe(
    start: &Start,
    desktop: &launch::Desktop,
    _told: Box<dyn FnMut(sixstar::engine::audio::Reach) + Send>,
) -> Result<launch::Game, launch::StartError> {
    let path = executable(start);
    assert!(matches!(start.isolation, Isolation::Sandbox(_)));
    let expected = fs::read(desktop.host.person_home.join("expected")).expect("expected state");
    assert_view(start, expected == b"on");
    fs::write(
        desktop.host.person_home.join("observed"),
        path.to_str().expect("Unicode"),
    )
    .expect("record the executable");
    Err(launch::StartError::AlreadyRunning)
}

/// The files the game would load, by their names. Empty also without a folder for them.
type Loaded = Vec<(String, Vec<u8>)>;

fn loaded(start: &Start) -> Loaded {
    let exe = executable(start);
    assert_eq!(fs::read(&exe).expect("the selected executable"), b"MZ");
    let mut files = Vec::new();
    visit_loaded(&exe.with_file_name("mods"), "", &mut files);
    files.sort();
    files
}

fn visit_loaded(folder: &Path, prefix: &str, out: &mut Loaded) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("one directory entry").path();
        let name = path.file_name().expect("a name").to_string_lossy();
        let key = if prefix.is_empty() {
            name.into_owned()
        } else {
            format!("{prefix}/{name}")
        };
        if path.is_dir() {
            visit_loaded(&path, &key, out);
        } else {
            out.push((key, fs::read(&path).expect("a file the game can read")));
        }
    }
}

/// Stands in for the game: it writes down what it would load.
fn record(
    start: &Start,
    desktop: &launch::Desktop,
    _told: Box<dyn FnMut(sixstar::engine::audio::Reach) + Send>,
) -> Result<launch::Game, launch::StartError> {
    let files = serde_json::to_vec(&loaded(start)).expect("the files as JSON");
    fs::write(desktop.host.person_home.join("observed"), files).expect("record the files");
    Err(launch::StartError::AlreadyRunning)
}

/// What the start gets, or why it is refused, as `--play` says it.
fn command(fixture: &Fixture) -> Result<Loaded, String> {
    plan_on(
        true,
        None,
        &folders(fixture),
        Lists::open,
        || Some(fixture.path("home")),
        || panic!("sandbox is off"),
        |_| {
            let mut facts = report(Vec::new());
            facts.card = Some(card("Test card", Maker::Amd, 16384));
            facts
        },
    )
    .map(|planned| loaded(&planned.start))
}

struct Window {
    launcher: Launcher,
    screens: mpsc::Receiver<Screen>,
    /// The launcher shows a screen only when it differs from the last one.
    last: RefCell<Option<Screen>>,
    home: PathBuf,
}

impl Window {
    fn open(fixture: &Fixture, start: StartGame) -> Self {
        let config = folders(fixture).config;
        let wayland = fixture.wayland();
        let updates = Updates::start(offers(&config), &config, None, false, |_| {})
            .expect("the update thread");
        let (tx, screens) = mpsc::channel();
        let parts = Parts {
            folders: Ok(folders(fixture)),
            home: Some(fixture.path("home")),
            portal: Portal::at("unix:path=/nonexistent".into()),
            exe_from_folder: sixstar::engine::find::exe_from_folder,
            folder_from_exe: sixstar::engine::find::folder_from_exe,
            look: Arc::new(|_, _| None),
            check: Arc::new(move |_| {
                let mut facts = report(Vec::new());
                facts.card = Some(card("Test card", Maker::Amd, 16384));
                facts.wayland = Some(wayland.clone());
                facts
            }),
            trial: Arc::new(|| sixstar::engine::hardware::Sandbox::Works),
            log: Arc::new(|_| {}),
            prepare: setup::prepare,
            reset: |_, _, _, _, _| panic!("unexpected reset"),
            winecfg: |_, _, _, _, _, _| panic!("unexpected tool"),
            start,
            updates: Some(Arc::new(updates)),
            update_events: None,
            clock: SystemTime::now,
            download_folder: None,
            person: Person {
                user: "zebra".to_owned(),
                host: "stripes".to_owned(),
                home: fixture.path("home"),
                folders: Vec::new(),
            },
            look_up: Arc::new(|_, _| panic!("no lookups")),
            install_build: Arc::new(|_, _, _, _, _| panic!("no downloads")),
            ask_site: Arc::new(|| Some(200)),
            open_browser: Arc::new(|_| Ok(())),
        };
        let launcher = Launcher::start(parts, move |screen| {
            drop(tx.send(screen));
        })
        .expect("start the launcher");
        Self {
            launcher,
            screens,
            last: RefCell::default(),
            home: fixture.path("home"),
        }
    }

    fn until(&self, want: impl Fn(&Screen) -> bool) -> Screen {
        let mut last = self.last.borrow_mut();
        loop {
            if let Some(screen) = last.as_ref().filter(|screen| want(screen)) {
                return screen.clone();
            }
            let next = self.screens.recv_timeout(Duration::from_secs(30));
            *last = Some(next.expect("a screen"));
        }
    }

    /// Presses Play: what the start got, or the sentence that refused it.
    fn play(&self) -> Result<Loaded, String> {
        self.launcher.handle(Event::Back);
        self.until(|s| s.page == Page::Main && matches!(s.stage, Stage::Ready | Stage::Failed(_)));
        self.launcher.handle(Event::Play);
        self.until(|s| matches!(s.stage, Stage::Getting(_)));
        let screen = self.until(|s| matches!(s.stage, Stage::Failed(_)));
        let Stage::Failed(sentence) = screen.stage else {
            unreachable!("the stage waited for")
        };
        let observed = self.home.join("observed");
        match fs::read(&observed) {
            Ok(files) => {
                fs::remove_file(observed).expect("clear what was recorded");
                Ok(serde_json::from_slice(&files).expect("the recorded files"))
            }
            Err(_) => Err(sentence),
        }
    }

    /// The card of the one mod, or `None` when there is none.
    fn card(&self) -> Option<ModCard> {
        self.launcher.handle(Event::OpenMods);
        let screen = self.until(|s| s.page == Page::Mods);
        assert!(screen.mods.cards.len() < 2, "one mod");
        screen.mods.cards.into_iter().next()
    }

    /// Carries out one action on the mod and gives its card once that is done.
    fn change(&self, action: impl FnOnce(String) -> ModAction) -> Option<ModCard> {
        let key = self.card().expect("a mod").key;
        self.launcher.handle(Event::Mod(action(key)));
        self.until(|s| s.mods.cards.iter().any(|card| card.work.is_some()));
        self.until(|s| s.mods.cards.iter().all(|card| card.work.is_none()))
            .mods
            .cards
            .into_iter()
            .next()
    }

    fn turn(&self, on: bool) -> ModCard {
        self.change(|key| ModAction::Enable(key, on))
            .expect("the mod stays installed")
    }
}

/// Plays both ways, which have to agree, and gives what loads or both refusals.
fn play_both_ways(fixture: &Fixture) -> Result<Loaded, [String; 2]> {
    let command = command(fixture);
    let window = Window::open(fixture, record).play();
    match (command, window) {
        (Ok(command), Ok(window)) => {
            assert_eq!(command, window);
            Ok(window)
        }
        (Err(command), Err(window)) => Err([command, window]),
        (command, window) => panic!("--play: {command:?}, the window: {window:?}"),
    }
}

/// Both refusals name `what`, and none sends the person to look at permissions or free space.
fn assert_named(fixture: &Fixture, what: &str) {
    let refused = play_both_ways(fixture).expect_err("a refused start");
    for sentence in refused {
        assert!(sentence.contains(what), "{what}: {sentence}");
        assert!(!sentence.contains("permission"), "{what}: {sentence}");
    }
}

fn beam(bytes: &[u8]) -> Loaded {
    vec![("beam.asi".to_owned(), bytes.to_vec())]
}

/// The one mod's own folder, below the store.
fn package(fixture: &Fixture) -> PathBuf {
    let store = Store::read(&fixture.data()).expect("the store");
    let [item] = store.installed() else {
        panic!("the installed copy")
    };
    let mut state = State::open(folders(fixture)).expect("open the settings");
    item.folder(&state.judge().expect("claim the data folder"))
}

const ACTIVE: &str = "data/tools/.mods/current/active";

#[test]
fn an_edited_mod_of_the_persons_own_starts_both_ways_with_its_new_bytes() {
    let fixture = installed();
    assert_eq!(play_both_ways(&fixture), Ok(beam(b"light")));
    for bytes in [b"brighter".as_slice(), b"", b"dim"] {
        // Through the link the game loads it by.
        fs::write(fixture.path(ACTIVE).join("beam.asi"), bytes).unwrap();
        assert_eq!(play_both_ways(&fixture), Ok(beam(bytes)));
    }
    let window = Window::open(&fixture, record);
    assert_eq!(window.turn(false).problem, None);
    assert_eq!(window.play(), Ok(Vec::new()));
    assert_eq!(window.turn(true).problem, None);
    assert_eq!(window.play(), Ok(beam(b"dim")));
    assert_eq!(window.change(ModAction::Remove), None);
    assert_eq!(window.play(), Ok(Vec::new()));
    drop(window);
    assert_eq!(command(&fixture), Ok(Vec::new()));
}

/// Turned into a mod of the signed list, which these tests cannot install.
#[test]
fn an_edited_listed_mod_is_named_and_the_window_leads_back_to_play() {
    let fixture = installed();
    let index = fixture.path("data/tools/.mods/current/installed.json");
    let text = fs::read_to_string(&index).unwrap();
    let listed = format!(
        r#""origin":{{"Listed":{{"id":"beam","package":"{}"}}}}"#,
        "0".repeat(64)
    );
    let changed = text.replace(r#""origin":"Local""#, &listed);
    assert_ne!(changed, text);
    fs::write(index, changed).unwrap();
    assert_eq!(play_both_ways(&fixture), Ok(beam(b"light")));
    let file = package(&fixture).join("beam.asi");
    fs::write(&file, b"other").unwrap();
    assert_named(&fixture, "beam.asi");
    let window = Window::open(&fixture, record);
    let off = window.turn(false);
    assert_eq!((off.enabled, off.problem), (Some(false), None));
    assert_eq!(window.play(), Ok(Vec::new()));
    let refused = window.turn(true);
    assert_eq!(refused.enabled, Some(false));
    assert!(refused.problem.is_some_and(|why| why.contains("beam.asi")));
    assert_eq!(fs::read(&file).unwrap(), b"other");
    assert_eq!(window.change(ModAction::Remove), None);
    assert!(!file.try_exists().unwrap());
    assert_eq!(window.play(), Ok(Vec::new()));
}

#[test]
fn a_mod_without_its_file_is_named_and_the_window_leads_back_to_play() {
    for remove in [false, true] {
        let fixture = installed();
        fs::remove_file(package(&fixture).join("beam.asi")).unwrap();
        assert_named(&fixture, "beam.asi");
        let window = Window::open(&fixture, record);
        if remove {
            assert_eq!(window.change(ModAction::Remove), None);
        } else {
            assert_eq!(window.turn(false).problem, None);
        }
        assert_eq!(window.play(), Ok(Vec::new()));
    }
}

/// A file dropped there, and one an editor saved in the place of a link.
#[test]
fn a_file_dropped_among_the_mods_is_named_and_plays_once_it_is_moved_out() {
    for name in ["notes.log", "beam.asi"] {
        let fixture = installed();
        assert_eq!(play_both_ways(&fixture), Ok(beam(b"light")));
        let dropped = fixture.path(ACTIVE).join(name);
        if name == "beam.asi" {
            fs::remove_file(&dropped).unwrap();
        }
        fs::write(&dropped, b"mine").unwrap();
        assert_named(&fixture, name);
        let window = Window::open(&fixture, record);
        let refused = window.turn(false);
        assert_eq!(refused.enabled, Some(true));
        assert!(refused.problem.is_some_and(|why| why.contains(name)));
        assert_eq!(fs::read(&dropped).unwrap(), b"mine");
        fs::rename(&dropped, fixture.path("out")).unwrap();
        assert_eq!(window.play(), Ok(beam(b"light")));
        drop(window);
        assert_eq!(command(&fixture), Ok(beam(b"light")));
        assert_eq!(fs::read(fixture.path("out")).unwrap(), b"mine");
    }
}

/// Deleted while the window is open, broken first and as it was: the start and the page agree.
#[test]
fn a_deleted_store_starts_both_ways_without_mods_and_a_broken_one_says_how() {
    for broken in [false, true] {
        let fixture = installed();
        assert_eq!(play_both_ways(&fixture), Ok(beam(b"light")));
        let store = fixture.path("data/tools/.mods");
        if broken {
            fs::write(store.join("current/installed.json"), b"{").unwrap();
            assert_named(&fixture, "tools/.mods");
        }
        let window = Window::open(&fixture, record);
        assert_eq!(window.card().is_some(), !broken);
        fs::remove_dir_all(&store).unwrap();
        assert_eq!(window.play(), Ok(Vec::new()));
        assert_eq!(window.card(), None);
        let screen = {
            window.launcher.handle(Event::Back);
            window.until(|s| s.page == Page::Main);
            window.launcher.handle(Event::OpenMods);
            window.until(|s| s.page == Page::Mods)
        };
        assert_eq!(screen.mods.status, None);
        drop(window);
        assert_eq!(command(&fixture), Ok(Vec::new()));
        assert!(!store.try_exists().unwrap());
    }
}

fn move_tools_behind_a_link(fixture: &Fixture) -> PathBuf {
    let tools = fixture.path("data/tools");
    let place = fixture.path("drive");
    fs::rename(&tools, &place).expect("move the folder");
    // The Windows folder as this Proton left it at its new place: updating it needs a real one.
    let mark = fixture.path("data/game/prefix/.sixstar-made");
    let proton = fs::read_to_string(&mark).expect("the prefix's mark");
    let inside = Path::new(&proton)
        .strip_prefix(&tools)
        .expect("a downloaded Proton");
    let moved = place.join(inside);
    fs::write(&mark, moved.as_os_str().as_encoded_bytes()).expect("mark the prefix");
    std::os::unix::fs::symlink(&place, tools).expect("link to its new place");
    place
}

#[test]
fn a_tools_folder_moved_behind_a_link_plays_both_ways_and_a_lost_one_is_named() {
    let fixture = installed();
    assert_eq!(play_both_ways(&fixture), Ok(beam(b"light")));
    let place = move_tools_behind_a_link(&fixture);
    assert_eq!(play_both_ways(&fixture), Ok(beam(b"light")));
    let window = Window::open(&fixture, record);
    assert_eq!(window.turn(false).problem, None);
    assert_eq!(window.play(), Ok(Vec::new()));
    assert_eq!(window.turn(true).problem, None);
    assert_eq!(window.play(), Ok(beam(b"light")));
    drop(window);
    let unplugged = fixture.path("unplugged");
    fs::rename(&place, &unplugged).unwrap();
    assert_named(&fixture, place.to_str().unwrap());
    fs::rename(&unplugged, &place).unwrap();
    assert_eq!(play_both_ways(&fixture), Ok(beam(b"light")));
}

/// The last moment a start can still be refused: everything is ready, and the game is not started.
#[test]
fn a_tools_folder_that_changes_after_the_setup_starts_nothing() {
    for (replaced, chained) in [(false, false), (true, false), (false, true)] {
        let fixture = installed();
        let place = move_tools_behind_a_link(&fixture);
        let (link, aside, hop) = (
            fixture.path("data/tools"),
            fixture.path("aside"),
            fixture.path("hop"),
        );
        if chained {
            std::os::unix::fs::symlink(&place, &hop).unwrap();
            fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(&hop, &link).unwrap();
        }
        let planned = plan_on(
            true,
            None,
            &folders(&fixture),
            Lists::open,
            || Some(fixture.path("home")),
            || panic!("sandbox is off"),
            |_| {
                let mut facts = report(Vec::new());
                facts.card = Some(card("Test card", Maker::Amd, 16384));
                facts
            },
        )
        .expect("a start behind the link");
        assert!(executable(&planned.start).starts_with(&place));
        assert!(planned.start.program.starts_with(&place));
        // The same files at both places: only which folder it is tells them apart.
        let copied = std::process::Command::new("cp")
            .arg("-a")
            .args([&place, &fixture.path("other")])
            .status()
            .expect("run cp");
        assert!(copied.success());
        if replaced {
            fs::rename(&place, &aside).unwrap();
            fs::rename(fixture.path("other"), &place).unwrap();
        } else if chained {
            fs::rename(&hop, &aside).unwrap();
            std::os::unix::fs::symlink(fixture.path("other"), &hop).unwrap();
        } else {
            fs::rename(&link, &aside).unwrap();
            std::os::unix::fs::symlink(fixture.path("other"), &link).unwrap();
        }
        let refused = launch::start(&planned.start, &fixture.desktop(), |_| {});
        assert!(
            matches!(
                refused,
                Err(launch::StartError::Tools(mods::Error::MovedTools))
            ),
            "{refused:?}"
        );
        assert!(!planned.start.batch.try_exists().unwrap());
        // As it was, the same start goes ahead.
        if replaced {
            fs::rename(&place, fixture.path("other")).unwrap();
            fs::rename(&aside, &place).unwrap();
        } else if chained {
            fs::remove_file(&hop).unwrap();
            fs::rename(&aside, &hop).unwrap();
        } else {
            fs::remove_file(&link).unwrap();
            fs::rename(&aside, &link).unwrap();
        }
        let game = launch::start(&planned.start, &fixture.desktop(), |_| {}).expect("the start");
        drop(game.wait());
        assert!(planned.start.batch.try_exists().unwrap());
    }
}

#[test]
fn window_play_reaches_the_same_prepared_files_after_a_switch() {
    let fixture = installed();
    install_builds(&fixture);
    let config = folders(&fixture).config;
    let mut settings = Settings::load(&config).settings;
    settings.sandbox_off = false;
    settings.save(&config).unwrap();
    let window = Window::open(&fixture, observe);
    let launcher = &window.launcher;
    let until = |want: &dyn Fn(&Screen) -> bool| window.until(want);
    until(&|screen| {
        screen.stage == Stage::Ready
            && matches!(screen.builds.cards.as_slice(), [_, flat, deep] if flat.installed && deep.installed)
    });
    for (index, on) in [
        (0, true),
        (1, true),
        (2, true),
        (2, false),
        (1, false),
        (0, false),
        (0, true),
        (1, true),
        (2, true),
    ] {
        let build = usize::checked_sub(index, 1).and_then(|i| BUILDS.get(i));
        launcher.handle(Event::ChooseBuild(
            build.map_or(BuildRef::Official, |(id, _)| BuildRef::Id((*id).to_owned())),
        ));
        launcher.handle(Event::OpenMods);
        let screen = until(&|s| s.page == Page::Mods);
        let [item] = screen.mods.cards.as_slice() else {
            panic!("one mod")
        };
        if item.enabled != Some(on) {
            launcher.handle(Event::Mod(ModAction::Enable(item.key.clone(), on)));
            until(&|s| s.mods.cards[0].enabled == Some(on) && s.mods.cards[0].work.is_none());
        }
        launcher.handle(Event::Back);
        until(&|s| {
            s.page == Page::Main
                && s.builds.chosen == index
                && matches!(s.stage, Stage::Ready | Stage::Failed(_))
        });
        fs::write(fixture.path("home/expected"), if on { "on" } else { "off" }).unwrap();
        launcher.handle(Event::Play);
        until(&|s| matches!(s.stage, Stage::Getting(_)));
        until(&|s| matches!(s.stage, Stage::Failed(_)));
        let observed = fixture.path("home/observed");
        let exe = PathBuf::from(fs::read_to_string(&observed).expect("the start was reached"));
        if let Some((id, name)) = build {
            assert_eq!(exe, prepared(&fixture, id, name));
        } else {
            assert!(exe.starts_with(fixture.path("data/tools/.setup/larp")));
        }
        assert_eq!(fs::read(exe).unwrap(), b"MZ");
        fs::remove_file(observed).unwrap();
    }
}

#[test]
fn the_command_and_the_window_load_the_same_mod_and_helper_files() {
    let fixture = installed();
    let mut state = State::open(folders(&fixture)).unwrap();
    let data = state.judge().unwrap();
    let hook_file = fixture.path("ViceHook.dll");
    fs::write(&hook_file, b"hook").unwrap();
    mods::inspect(&hook_file)
        .unwrap()
        .import(&data, &Cancel::default())
        .unwrap();
    let index = fixture.path("data/tools/.mods/current/installed.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&index).unwrap()).unwrap();
    {
        let installed = value["installed"].as_array_mut().unwrap();
        let hook = installed.remove(1);
        installed[0]["origin"] =
            serde_json::json!({"Listed": {"id": "beam", "package": "0".repeat(64)}});
        installed[0]["needs"] = serde_json::json!(["hook"]);
        value["helpers"] = serde_json::json!([{
            "id": "hook",
            "name": "ViceHook",
            "package": "1".repeat(64),
            "slot": hook["slot"],
            "contents": hook["contents"],
        }]);
    }
    fs::write(&index, value.to_string()).unwrap();
    let store = Store::read(data.path()).unwrap();
    let [item] = store.installed() else {
        panic!("one listed mod")
    };
    assert_eq!(item.id(), Some("beam"));
    mods::set_enabled(&data, item, true).unwrap();
    drop(data);
    drop(state);
    let mut loaded = play_both_ways(&fixture).expect("both start");
    loaded.sort();
    assert_eq!(
        loaded,
        [
            ("ViceHook.dll".to_owned(), b"hook".to_vec()),
            ("beam.asi".to_owned(), b"light".to_vec()),
        ]
    );
    fs::write(fixture.path(ACTIVE).join("ViceHook.dll"), b"other").unwrap();
    let refused = play_both_ways(&fixture).expect_err("a changed helper refuses both");
    for sentence in refused {
        assert!(sentence.contains("ViceHook"), "{sentence}");
        assert!(!sentence.contains("permission"), "{sentence}");
    }
    fs::write(fixture.path(ACTIVE).join("ViceHook.dll"), b"hook").unwrap();
    assert_eq!(play_both_ways(&fixture).unwrap().len(), 2);
}

fn fixture_with(files: &[(&str, &[u8])]) -> Fixture {
    let fixture = Fixture::new();
    fixture.set_up("exit 91");
    let mut settings = Settings::default();
    settings.game_folder = Some(fixture.path("disk/Game Folder"));
    settings.game_exe = Some(fixture.path("disk/Game Folder/game.exe"));
    settings.sandbox_off = true;
    settings.daily_update_check = false;
    fixture.write_settings(&settings);
    let source = fixture.path("source");
    for (name, bytes) in files {
        let path = source.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("make the folders");
        fs::write(path, bytes).expect("write the mod file");
    }
    let mut state = State::open(folders(&fixture)).expect("open the settings");
    let data = state.judge().expect("claim the data folder");
    mods::inspect(&source)
        .expect("inspect the mod")
        .import(&data, &Cancel::default())
        .expect("import the mod");
    fixture
}

fn set_script(fixture: &Fixture, actions: &[(&str, &str, &str)]) {
    let text = serde_json::to_vec(actions).expect("the script as JSON");
    fs::write(fixture.path("home/script"), text).expect("write the game's script");
}

fn clear_script(fixture: &Fixture) {
    drop(fs::remove_file(fixture.path("home/script")));
}

fn results(fixture: &Fixture) -> Vec<(String, String)> {
    let text = fs::read(fixture.path("home/results")).expect("the game's results");
    serde_json::from_slice(&text).expect("the results as JSON")
}

/// Stands in for the game, records the files it sees, then carries out `home/script`: each action
/// is `(verb, path below game/mods, text)`.
fn scripted(
    start: &Start,
    desktop: &launch::Desktop,
    _told: Box<dyn FnMut(sixstar::engine::audio::Reach) + Send>,
) -> Result<launch::Game, launch::StartError> {
    let files = serde_json::to_vec(&loaded(start)).expect("the files as JSON");
    let home = &desktop.host.person_home;
    fs::write(home.join("observed"), files).expect("record the files");
    let Ok(text) = fs::read_to_string(home.join("script")) else {
        return Err(launch::StartError::AlreadyRunning);
    };
    let actions: Vec<(String, String, String)> =
        serde_json::from_str(&text).expect("the script as JSON");
    let mods = start.data_folder.join("game/mods");
    let mut done = Vec::new();
    for (verb, name, data) in actions {
        let path = mods.join(&name);
        let outcome = match verb.as_str() {
            "write" => {
                fs::create_dir_all(path.parent().expect("a parent")).expect("make the folders");
                fs::write(&path, data.as_bytes())
                    .map_or_else(|error| error.to_string(), |()| "ok".to_owned())
            }
            "try_write" => fs::write(&path, data.as_bytes())
                .map_or_else(|error| error.to_string(), |()| "ok".to_owned()),
            other => panic!("unknown action {other:?}"),
        };
        done.push((name, outcome));
    }
    fs::write(
        home.join("results"),
        serde_json::to_vec(&done).expect("results as JSON"),
    )
    .expect("record the results");
    Err(launch::StartError::AlreadyRunning)
}

/// What lies in `game/mods`, by its path below it.
fn game_tree(fixture: &Fixture) -> BTreeMap<String, Vec<u8>> {
    fn visit(folder: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        for entry in entries {
            let entry = entry.expect("one entry");
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let key = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let kind = fs::symlink_metadata(&path).expect("stat").file_type();
            if kind.is_dir() {
                visit(&path, &key, out);
            } else {
                out.insert(key, fs::read(&path).expect("a readable file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(&fixture.path("data/game/mods"), "", &mut out);
    out
}

fn value<'a>(tree: &'a BTreeMap<String, Vec<u8>>, key: &str) -> Option<&'a [u8]> {
    tree.get(key).map(Vec::as_slice)
}

#[test]
fn settings_and_changed_files_survive_the_next_start_and_an_update() {
    let fixture = fixture_with(&[
        ("m.asi", b"code-v1"),
        ("m/data.txt", b"v1-data"),
        ("m/note.txt", b"v1-note"),
    ]);
    let window = Window::open(&fixture, scripted);
    set_script(
        &fixture,
        &[
            ("write", "m/settings.ini", "lang=zh"),
            ("write", "m/data.txt", "changed"),
        ],
    );
    let first = window.play().expect("the first start");
    assert!(
        first
            .iter()
            .any(|(name, bytes)| name == "m.asi" && bytes == b"code-v1"),
        "{first:?}"
    );
    drop(window);
    let tree = game_tree(&fixture);
    assert_eq!(value(&tree, "m/settings.ini"), Some(b"lang=zh".as_slice()));
    assert_eq!(value(&tree, "m/data.txt"), Some(b"changed".as_slice()));
    assert_eq!(value(&tree, "m/note.txt"), Some(b"v1-note".as_slice()));
    assert!(
        fs::symlink_metadata(fixture.path("data/game/mods/m.asi"))
            .expect("the code file")
            .file_type()
            .is_symlink()
    );

    // The next start, by --play and by the window's Play, finds what the game wrote.
    let second = play_both_ways(&fixture).expect("the second start");
    assert!(
        second
            .iter()
            .any(|(name, bytes)| name == "m/settings.ini" && bytes == b"lang=zh"),
        "{second:?}"
    );
    assert!(
        second
            .iter()
            .any(|(name, bytes)| name == "m/data.txt" && bytes == b"changed"),
        "{second:?}"
    );

    // An update brings new bytes for an untouched file, and the changed file stays.
    let package_dir = package(&fixture);
    fs::write(package_dir.join("m.asi"), b"code-v2").expect("the update's code");
    fs::write(package_dir.join("m/data.txt"), b"v2-data").expect("the update's data");
    fs::write(package_dir.join("m/note.txt"), b"v2-note").expect("the update's note");
    let updated = play_both_ways(&fixture).expect("the start after the update");
    assert!(
        updated
            .iter()
            .any(|(name, bytes)| name == "m.asi" && bytes == b"code-v2"),
        "{updated:?}"
    );
    assert!(
        updated
            .iter()
            .any(|(name, bytes)| name == "m/note.txt" && bytes == b"v2-note"),
        "{updated:?}"
    );
    let tree = game_tree(&fixture);
    assert_eq!(value(&tree, "m/data.txt"), Some(b"changed".as_slice()));
    assert_eq!(value(&tree, "m/settings.ini"), Some(b"lang=zh".as_slice()));
    assert_eq!(value(&tree, "m/note.txt"), Some(b"v2-note".as_slice()));

    // An update whose data file is unchanged still brings the new code.
    let package_dir = package(&fixture);
    fs::write(package_dir.join("m.asi"), b"code-v3").expect("the third code");
    fs::write(package_dir.join("m/data.txt"), b"v2-data").expect("the same data");
    let unchanged = play_both_ways(&fixture).expect("the start with unchanged data");
    assert!(
        unchanged
            .iter()
            .any(|(name, bytes)| name == "m.asi" && bytes == b"code-v3"),
        "{unchanged:?}"
    );
    let tree = game_tree(&fixture);
    assert_eq!(value(&tree, "m/data.txt"), Some(b"changed".as_slice()));
    assert_eq!(value(&tree, "m/settings.ini"), Some(b"lang=zh".as_slice()));
}

#[test]
fn a_code_file_written_by_the_game_is_refused_and_a_stray_code_file_is_set_aside() {
    let fixture = fixture_with(&[("m.asi", b"code"), ("m/data.txt", b"v1")]);
    let package_dir = package(&fixture);
    fs::set_permissions(package_dir.join("m.asi"), fs::Permissions::from_mode(0o444))
        .expect("make the code read-only as the tools folder is");
    let window = Window::open(&fixture, scripted);
    set_script(
        &fixture,
        &[("try_write", "m.asi", "evil"), ("write", "evil.asi", "bad")],
    );
    window.play().expect("the first start");
    drop(window);
    let done = results(&fixture);
    let refused = done
        .iter()
        .find(|(name, _)| name == "m.asi")
        .expect("the attempt");
    assert_ne!(refused.1, "ok", "{done:?}");
    assert_eq!(fs::read(package_dir.join("m.asi")).unwrap(), b"code");
    assert_eq!(
        fs::read(fixture.path("data/game/mods/m.asi")).unwrap(),
        b"code"
    );
    let second = play_both_ways(&fixture).expect("the next start");
    assert!(
        second
            .iter()
            .all(|(name, _)| !name.to_ascii_lowercase().ends_with(".asi") || name == "m.asi"),
        "{second:?}"
    );
    assert_eq!(
        fs::read(fixture.path("data/game/mods-set-aside/evil.asi")).unwrap(),
        b"bad"
    );
    assert!(
        !fixture
            .path("data/game/mods/evil.asi")
            .try_exists()
            .unwrap()
    );
}

#[test]
fn settings_come_back_after_the_mod_is_off_and_after_it_is_installed_again() {
    let fixture = fixture_with(&[
        ("m.asi", b"code"),
        ("m/data.txt", b"v1"),
        ("m/note.txt", b"note"),
    ]);
    let window = Window::open(&fixture, scripted);
    set_script(&fixture, &[("write", "m/settings.ini", "saved")]);
    window.play().expect("the first start");
    assert_eq!(
        value(&game_tree(&fixture), "m/settings.ini"),
        Some(b"saved".as_slice())
    );
    drop(window);
    let window = Window::open(&fixture, record);
    set_script(&fixture, &[]);
    let off = window.turn(false);
    assert_eq!((off.enabled, off.problem), (Some(false), None));
    window.play().expect("the start while off");
    let tree = game_tree(&fixture);
    assert_eq!(
        tree.keys().cloned().collect::<Vec<_>>(),
        ["m/settings.ini".to_owned()],
        "{tree:?}"
    );
    let on = window.turn(true);
    assert_eq!((on.enabled, on.problem), (Some(true), None));
    window.play().expect("the start while on");
    let tree = game_tree(&fixture);
    assert_eq!(value(&tree, "m/settings.ini"), Some(b"saved".as_slice()));
    assert_eq!(value(&tree, "m.asi"), Some(b"code".as_slice()));
    assert_eq!(value(&tree, "m/data.txt"), Some(b"v1".as_slice()));
    assert_eq!(value(&tree, "m/note.txt"), Some(b"note".as_slice()));
    assert_eq!(window.change(ModAction::Remove), None);
    window.play().expect("the start after removal");
    let tree = game_tree(&fixture);
    assert_eq!(
        tree.keys().cloned().collect::<Vec<_>>(),
        ["m/settings.ini".to_owned()],
        "{tree:?}"
    );
    drop(window);
    let mut state = State::open(folders(&fixture)).expect("open the settings");
    let data = state.judge().expect("claim the data folder");
    mods::inspect(&fixture.path("source"))
        .expect("inspect the mod")
        .import(&data, &Cancel::default())
        .expect("install it again");
    drop(data);
    drop(state);
    let again = play_both_ways(&fixture).expect("the start after installing it again");
    assert_eq!(
        value(&game_tree(&fixture), "m/settings.ini"),
        Some(b"saved".as_slice())
    );
    assert!(
        again
            .iter()
            .any(|(name, bytes)| name == "m.asi" && bytes == b"code"),
        "{again:?}"
    );
}

fn install_builds_with_own(fixture: &Fixture) {
    let config = folders(fixture).config;
    let sources = sources(&config);
    for (id, exe) in BUILDS {
        let source = &sources[id];
        let tool = format!("maker-{}", source.key());
        let package = serde_json::json!({"sha256": "0".repeat(64)});
        let version = fixture.version(&tool, "1", &package, &serde_json::json!("Zip"));
        let path = version.join("files").join(exe);
        fs::create_dir_all(path.parent().expect("the release")).expect("create the layout");
        fs::write(&path, b"MZ").expect("inert executable");
        let entries = if id == "plane" {
            let own = version.join("files/mods/own/own.txt");
            fs::create_dir_all(own.parent().expect("the own mods")).expect("make its folder");
            fs::write(version.join("files/mods/own.asi"), b"build-code").expect("own code");
            fs::write(&own, b"build-data").expect("own data");
            let name = |name: &str| serde_json::json!({"Unix": name.as_bytes()});
            let file = |size: u64, executable: bool| {
                serde_json::json!({"File": {
                    "size": size,
                    "sha256": "0".repeat(64),
                    "executable": executable,
                }})
            };
            serde_json::json!([
                [name(exe), file(2, true)],
                [name("mods/own.asi"), file(10, false)],
                [name("mods/own/own.txt"), file(10, false)],
            ])
        } else {
            serde_json::json!([])
        };
        let record = serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": entries,
        });
        fs::write(version.join("record.json"), record.to_string()).expect("rewrite the record");
        let record = serde_json::json!({
            "source": source, "version": "1", "published": 1, "fraction": "",
            "alternate": false, "sha256": "0".repeat(64),
        });
        fs::write(
            version.with_file_name(".installed.json"),
            record.to_string(),
        )
        .expect("the chosen build's record");
    }
    let mut settings = Settings::load(&config).settings;
    settings.warned_sources = sources;
    settings.sandbox_off = false;
    settings.save(&config).expect("keep the consent");
}

#[test]
fn two_builds_in_turn_load_their_own_and_the_persons_mods_with_the_same_settings() {
    let fixture = fixture_with(&[("m.asi", b"person-code"), ("m/data.txt", b"v1")]);
    install_builds_with_own(&fixture);
    let config = folders(&fixture).config;
    let mut settings = Settings::load(&config).settings;
    settings.sandbox_off = false;
    settings.save(&config).unwrap();
    let window = Window::open(&fixture, scripted);
    window.until(|screen| {
        screen.stage == Stage::Ready
            && matches!(screen.builds.cards.as_slice(), [_, flat, deep] if flat.installed && deep.installed)
    });
    let choose = |id: &str, index: usize| {
        window
            .launcher
            .handle(Event::ChooseBuild(BuildRef::Id(id.to_owned())));
        window.until(|screen: &Screen| {
            screen.page == Page::Main
                && screen.builds.chosen == index
                && matches!(screen.stage, Stage::Ready | Stage::Failed(_))
        });
    };
    let play = || {
        window.launcher.handle(Event::Play);
        window.until(|screen: &Screen| matches!(screen.stage, Stage::Getting(_)));
        let screen = window.until(|screen: &Screen| matches!(screen.stage, Stage::Failed(_)));
        assert!(matches!(screen.stage, Stage::Failed(_)));
        let observed = fixture.path("home/observed");
        let files = fs::read(&observed).expect("the start was reached");
        fs::remove_file(observed).expect("clear what was recorded");
        serde_json::from_slice::<Loaded>(&files).expect("the recorded files")
    };
    // The flat build brings its own mod; the game writes both its settings and the person's.
    choose("plane", 1);
    set_script(
        &fixture,
        &[
            ("write", "m/settings.ini", "shared"),
            ("write", "own/own.ini", "own-set"),
        ],
    );
    let first = play();
    let mut codes: Vec<_> = first
        .iter()
        .filter(|(name, _)| !name.contains('/'))
        .map(|(name, bytes)| (name.clone(), bytes.clone()))
        .collect();
    codes.sort();
    assert_eq!(
        codes,
        [
            ("m.asi".to_owned(), b"person-code".to_vec()),
            ("own.asi".to_owned(), b"build-code".to_vec()),
        ]
    );
    assert_eq!(
        value(&game_tree(&fixture), "own/own.txt"),
        Some(b"build-data".as_slice())
    );
    // The other build has no mods of its own: only the person's mod is loaded, and the settings
    // written so far stay.
    clear_script(&fixture);
    choose("prism", 2);
    let second = play();
    let codes: Vec<_> = second
        .iter()
        .filter(|(name, _)| !name.contains('/'))
        .map(|(name, bytes)| (name.clone(), bytes.clone()))
        .collect();
    assert_eq!(codes, [("m.asi".to_owned(), b"person-code".to_vec())]);
    let tree = game_tree(&fixture);
    assert_eq!(value(&tree, "m/settings.ini"), Some(b"shared".as_slice()));
    assert_eq!(value(&tree, "own/own.ini"), Some(b"own-set".as_slice()));
    assert!(!tree.contains_key("own.asi"));
    assert!(!tree.contains_key("own/own.txt"));
    // Back on the build with its own mod: its code and files are back, and both settings hold.
    choose("plane", 1);
    let third = play();
    let codes: Vec<_> = third
        .iter()
        .filter(|(name, _)| !name.contains('/'))
        .map(|(name, bytes)| (name.clone(), bytes.clone()))
        .collect();
    assert_eq!(
        codes,
        [
            ("m.asi".to_owned(), b"person-code".to_vec()),
            ("own.asi".to_owned(), b"build-code".to_vec()),
        ]
    );
    let tree = game_tree(&fixture);
    assert_eq!(value(&tree, "m/settings.ini"), Some(b"shared".as_slice()));
    assert_eq!(value(&tree, "own/own.ini"), Some(b"own-set".as_slice()));
    assert_eq!(value(&tree, "own/own.txt"), Some(b"build-data".as_slice()));
}
