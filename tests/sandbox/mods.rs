#[path = "../common/mod_view.rs"]
mod mod_view;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use sixstar::engine::builds::Installed;
use sixstar::engine::fetch::Cancel;
use sixstar::engine::find::join::Joined;
use sixstar::engine::launch::{self, Inputs, Isolation};
use sixstar::engine::mods;
use sixstar::engine::setup;
use sixstar::engine::state::{Folders, Settings, State};

use super::fixture::{Fixture, extra};
use super::questions;

#[test]
fn the_loading_view_is_read_only_and_removal_keeps_the_same_mount() {
    follow_every_change(&Fixture::new());
}

#[test]
fn the_loading_view_behind_a_linked_tools_folder_is_read_only_too() {
    let fixture = Fixture::new();
    let tools = fixture.path("home/.local/share/launcher/tools");
    let far = fixture.path("disk/far");
    fs::rename(&tools, &far).unwrap();
    symlink(&far, &tools).unwrap();
    follow_every_change(&fixture);
}

fn follow_every_change(fixture: &Fixture) {
    fixture.open_session();
    let mut state = State::open(Folders {
        data: fixture.path("home/.local/share/launcher"),
        config: fixture.path("home/.config/launcher"),
    })
    .unwrap();
    state.settings_mut().game_folder = Some(fixture.path("disk/original"));
    state.settings_mut().game_exe = Some(fixture.path("disk/title.exe"));
    let data = state.judge().unwrap();
    let root = data.path().join("tools/example");
    let source = fixture.path("disk/bundle");
    fs::create_dir_all(source.join("prefs")).unwrap();
    fs::write(source.join("beam.asi"), b"sample").unwrap();
    fs::write(source.join("prefs/size.ini"), b"small").unwrap();
    let store = mods::inspect(&source)
        .unwrap()
        .import(&data, &Cancel::default())
        .unwrap();
    let moved = fixture.path("disk/bundle-moved");
    fs::rename(&source, &moved).unwrap();
    let item = &store.installed()[0];
    let stored = item.folder(&data);
    let mut extra_write = fixture.sandbox(&[]);
    extra_write.extra.push(extra(stored.clone(), true));
    assert!(matches!(
        fixture.start(&extra_write),
        Err(sixstar::engine::sandbox::Error::Overlap { .. })
    ));
    let mut builds = Vec::new();
    for (source, id, exe) in [(1, "flat", "plane.exe"), (2, "deep", "bin/glow.exe")] {
        let release = root.join(id);
        fs::create_dir_all(release.join(exe).parent().unwrap()).unwrap();
        fs::write(release.join(exe), b"MZ").unwrap();
        fs::write(root.join("SDL3.dll"), b"input").unwrap();
        let build = Installed {
            source: [source; 32].into(),
            sha256: [0; 32].into(),
            id: id.into(),
            version: "v1".into(),
            root: release,
            executable: exe.into(),
            published: 1,
            fraction: String::new(),
            damaged: false,
            rules: sixstar::engine::list::Rules::default(),
            direct3d: None,
            engine: sixstar::engine::list::Engine::Larp,
        };
        let path = setup::prepare_build(&data, &build, &root).unwrap();
        assert_inside(fixture, &path, true);
        builds.push((build, path));
    }
    let off = mods::set_enabled(&data, item, false).unwrap();
    assert_eq!(fs::read(stored.join("beam.asi")).unwrap(), b"sample");
    assert_eq!(fs::read(stored.join("prefs/size.ini")).unwrap(), b"small");
    for (build, path) in &builds {
        assert_eq!(&setup::prepare_build(&data, build, &root).unwrap(), path);
        assert_inside(fixture, path, false);
    }
    let on = mods::set_enabled(&data, &off.installed()[0], true).unwrap();
    assert_eq!(on, store);
    for (build, path) in &builds {
        assert_eq!(&setup::prepare_build(&data, build, &root).unwrap(), path);
        assert_inside(fixture, path, true);
    }
    mods::remove(&data, item).unwrap();
    assert!(!stored.try_exists().unwrap());
    for (build, path) in builds {
        assert_eq!(setup::prepare_build(&data, &build, &root).unwrap(), path);
        assert_inside(fixture, &path, false);
    }
    assert!(!source.try_exists().unwrap());
    assert_eq!(fs::read(moved.join("beam.asi")).unwrap(), b"sample");
    assert_eq!(fs::read(moved.join("prefs/size.ini")).unwrap(), b"small");
    assert_eq!(
        fs::read(fixture.path("disk/original/data")).unwrap(),
        b"game data"
    );
}

fn assert_inside(fixture: &Fixture, path: &Path, present: bool) {
    let data = fixture.path("home/.local/share/launcher");
    let shown = setup::shown_folders(&data, None);
    // As a setup gives it: the place itself, without the link that can stand at `tools`.
    let tools = data.join("tools").canonicalize().expect("the tools folder");
    assert!(path.starts_with(&tools));
    let ready = setup::Ready {
        game: shown.game,
        read_only: vec![tools.clone()],
        larp_exe: path.to_owned(),
        proton: tools.join("compat"),
        umu_run: tools.join("runner"),
        umu_folders: data.join("game/runtime"),
        prefix: data.join("game/prefix"),
        saves: data.join("game/data"),
        caches: data.join("game/cache"),
        tools: mods::Tools::find(&data).expect("the tools folder"),
    };
    let joined = Joined {
        folder: fixture.game(),
        exe: fixture.game().join("title.exe"),
        read_only: vec![
            fixture.path("disk/original"),
            fixture.path("disk/title.exe"),
        ],
        kept: Vec::new(),
    };
    let mut settings = Settings::default();
    settings.controllers = false;
    settings.sound = false;
    let start = launch::plan(&Inputs {
        settings: &settings,
        card: None,
        preset: &[],
        ready: &ready,
        game: &joined,
        data_folder: &data,
        log: &shown.logs.join("last"),
        wayland: Some(&fixture.path("run/wayland-7")),
        processors: 4,
        build: None,
    })
    .expect("plan the sandboxed start");
    let chosen = mod_view::executable(&start);
    assert_eq!(chosen, path);
    let Isolation::Sandbox(fence) = start.isolation else {
        panic!("the sandbox must be on")
    };
    assert_eq!(fence.game, fixture.game());
    assert_eq!(fence.extra, [extra(shown.logs.join("last"), true)]);
    let view = chosen.with_file_name("mods");
    let exe = chosen.display();
    let view = view.display();
    let asked = questions(&format!(
        "read {exe}\nlist {view}\nread {view}/beam.asi\nread {view}/prefs/size.ini\n\
         write {view}/beam.asi\nwrite {view}/prefs/size.ini\nwrite {exe}\nwrite {view}"
    ));
    let (list, bytes, companion, write_code, write_copy, write_view) = if present {
        (
            "beam.asi prefs",
            "sample",
            "small",
            "Read-only file system",
            "ok",
            "ok",
        )
    } else {
        (
            "",
            "No such file or directory",
            "No such file or directory",
            "No such file or directory",
            "No such file or directory",
            "Read-only file system",
        )
    };
    let mut sandbox = fixture.sandbox(&asked);
    sandbox.game = fence.game;
    sandbox.read_only = fence.read_only;
    sandbox.read_only.push(sandbox.program.clone());
    sandbox.extra = fence.extra;
    sandbox.wayland = Some(fence.wayland);
    let running = fixture.start(&sandbox).expect("start the probe");
    super::wait_until("probe exit", || running.try_wait().is_some());
    assert!(running.wait().expect("wait for the probe").success());
    assert_eq!(
        fixture.answers(),
        format!(
            "read {exe} = MZ\nlist {view} = {list}\nread {view}/beam.asi = {bytes}\n\
             read {view}/prefs/size.ini = {companion}\nwrite {view}/beam.asi = {write_code}\n\
             write {view}/prefs/size.ini = {write_copy}\nwrite {exe} = Read-only file system\n\
             write {view} = {write_view}"
        )
    );
    drop(fs::remove_file(data.join("game/mods/written")));
}
