//! The same inert install through Play and through the command's own preparation path.

#[path = "../common/mod_view.rs"]
mod mod_view;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use sixstar::engine::fetch::Cancel;
use sixstar::engine::hardware::{Maker, Problem};
use sixstar::engine::launch::{self, Isolation, Start};
use sixstar::engine::list::Lists;
use sixstar::engine::mods::{self, Store};
use sixstar::engine::setup;
use sixstar::engine::state::{Folders, Settings, State};
use sixstar::engine::update::Updates;
use sixstar::ui::{Event, Launcher, ModAction, Page, Parts, Portal, Stage};

use super::fixture::{BUILT_IN, Fixture, win};
use super::plan_on;
use super::tests::{card, report};
use mod_view::executable;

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

fn install_builds(fixture: &Fixture) {
    for (id, exe) in BUILDS {
        let tool = format!("build-{id}");
        let package = serde_json::json!({"sha256": "0".repeat(64)});
        let version = fixture.version(&tool, "1", &package, &serde_json::json!("Zip"));
        let path = version.join("files").join(exe);
        fs::create_dir_all(path.parent().expect("the release")).expect("create the layout");
        fs::write(path, b"MZ").expect("inert executable");
        fs::write(
            version.with_file_name(".installed.json"),
            br#"{"version":"1","published":1}"#,
        )
        .expect("the chosen build's record");
    }
}

fn assert_view(start: &Start, enabled: bool) {
    let exe = executable(start);
    assert_eq!(fs::read(&exe).expect("the selected executable"), b"MZ");
    for (key, path) in [
        ("LARP_DATA_DIR", "game/data"),
        ("LARP_CACHE_DIR", "game/cache"),
    ] {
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
        folders(&fixture),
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
            folders(&fixture),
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
            assert_eq!(
                executable(&chosen.start),
                fixture.path(&format!("data/tools/.setup/builds/{id}/1/{exe}"))
            );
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

#[test]
fn window_play_reaches_the_same_prepared_files_after_a_switch() {
    let fixture = installed();
    install_builds(&fixture);
    let config = folders(&fixture).config;
    let mut settings = Settings::load(&config).settings;
    settings.sandbox_off = false;
    settings.save(&config).unwrap();
    let wayland = fixture.wayland();
    let updates = Updates::start(offers(&config), &config, None, false, |_| {}).unwrap();
    let (tx, rx) = mpsc::channel();
    let parts = Parts {
        folders: Ok(folders(&fixture)),
        home: Some(fixture.path("home")),
        portal: Portal::at("unix:path=/nonexistent".into()),
        exe_from_folder: sixstar::engine::find::exe_from_folder,
        folder_from_exe: sixstar::engine::find::folder_from_exe,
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
        start: observe,
        updates: Some(Arc::new(updates)),
        look_up: Arc::new(|_, _| panic!("no lookups")),
        install_build: Arc::new(|_, _, _, _, _| panic!("no downloads")),
    };
    let launcher = Launcher::start(parts, move |screen| {
        drop(tx.send(screen));
    })
    .unwrap();
    let until = |want: &dyn Fn(&sixstar::ui::Screen) -> bool| loop {
        let screen = rx.recv_timeout(Duration::from_secs(30)).expect("a screen");
        if want(&screen) {
            break screen;
        }
    };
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
        launcher.handle(Event::ChooseBuild(index));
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
        if let Some((id, name)) = index.checked_sub(1).and_then(|i| BUILDS.get(i)) {
            assert_eq!(
                exe,
                fixture.path(&format!("data/tools/.setup/builds/{id}/1/{name}"))
            );
        } else {
            assert!(exe.starts_with(fixture.path("data/tools/.setup/larp")));
        }
        assert_eq!(fs::read(exe).unwrap(), b"MZ");
        fs::remove_file(observed).unwrap();
    }
}
