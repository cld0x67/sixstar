use std::fs;
use std::path::{Path, PathBuf};

use sixstar::engine::builds::Installed;
use sixstar::engine::mods::{self, Error};
use sixstar::engine::setup::{self, SetupError};

use super::{Fixture, write};

fn build(fixture: &Fixture, id: &str, exe: &str) -> Installed {
    let root = fixture
        .data
        .path()
        .join(format!("tools/build-{id}/v1/files"));
    write(&root, exe, b"inert");
    Installed {
        id: id.to_owned(),
        version: "v1".to_owned(),
        published: 1,
        root,
        executable: exe.into(),
    }
}

fn prepare(fixture: &Fixture, build: &Installed) -> Result<PathBuf, SetupError> {
    let sdl = fixture.data.path().join("tools/controller");
    if !sdl.try_exists().expect("look for controller support") {
        write(&sdl, "SDL3.dll", b"controller");
    }
    setup::prepare_build(&fixture.data, build, &sdl)
}

fn view(fixture: &Fixture, build: &Installed) -> PathBuf {
    let exe = prepare(fixture, build).expect("prepare a build");
    assert_eq!(fs::read(&exe).expect("the selected executable"), b"inert");
    exe.with_file_name("mods")
}

fn names(path: &Path) -> Vec<String> {
    let mut paths: Vec<_> = fs::read_dir(path)
        .expect("open the view")
        .map(|entry| {
            entry
                .expect("read a name")
                .file_name()
                .into_string()
                .expect("Unicode name")
        })
        .collect();
    paths.sort();
    paths
}

#[test]
fn only_enabled_files_follow_the_executable_including_a_reused_layout() {
    let fixture = Fixture::new();
    let flat = build(&fixture, "square", "square.exe");
    let nested = build(&fixture, "round", "bin/core.exe");
    let folder = fixture.root.join("shapes");
    write(&folder, "light.dll", b"light");
    write(&folder, "prefs/main.ini", b"setting");
    let first = view(&fixture, &flat);
    assert!(!first.exists());
    let store = fixture.add(&folder);
    let [installed] = store.installed() else {
        panic!("one installed mod")
    };
    let stored = installed.folder(&fixture.data);
    let moved = fixture.root.join("moved");
    fs::rename(&folder, &moved).unwrap();
    for build in [&flat, &nested] {
        let active = view(&fixture, build);
        assert_eq!(names(&active), ["light.dll", "prefs"]);
        assert_eq!(fs::read(active.join("light.dll")).unwrap(), b"light");
        assert_eq!(fs::read(active.join("prefs/main.ini")).unwrap(), b"setting");
    }
    let off = mods::set_enabled(&fixture.data, installed, false).unwrap();
    assert_eq!(fixture.store(), off);
    assert_eq!(fs::read(stored.join("light.dll")).unwrap(), b"light");
    assert_eq!(fs::read(stored.join("prefs/main.ini")).unwrap(), b"setting");
    for build in [&nested, &flat] {
        assert_eq!(names(&view(&fixture, build)), Vec::<String>::new());
    }
    let on = mods::set_enabled(&fixture.data, &off.installed()[0], true).unwrap();
    assert_eq!(on, store);
    assert_eq!(
        fs::read(view(&fixture, &flat).join("light.dll")).unwrap(),
        b"light"
    );
    mods::remove(&fixture.data, installed).unwrap();
    assert!(!stored.try_exists().unwrap());
    assert_eq!(names(&view(&fixture, &nested)), Vec::<String>::new());
    assert_eq!(fs::read(moved.join("light.dll")).unwrap(), b"light");
    assert_eq!(
        fs::read(fixture.root.join("original/start.exe")).unwrap(),
        b"MZ"
    );
    assert_eq!(names(&flat.root), ["square.exe"]);
    assert_eq!(names(&nested.root.join("bin")), ["core.exe"]);
}

#[test]
fn conflicts_preserve_both_packages_and_identify_every_blocked_file() {
    let fixture = Fixture::new();
    let build = build(&fixture, "round", "bin/round.exe");
    let first = fixture.root.join("z");
    let second = fixture.root.join("a");
    for name in [
        "A.asi",
        "B.asi",
        "C.asi",
        "D.asi",
        "Caf\u{e9}.dll",
        "options",
    ] {
        write(&first, name, b"first");
    }
    for name in [
        "a.asi",
        "b.asi",
        "c.asi",
        "d.asi",
        "CAFE\u{301}.dll",
        "Options/x",
        "free.dll",
    ] {
        write(&second, name, b"next");
    }
    fixture.add(&first);
    let store = fixture.add(&second);
    let [one, two] = store.installed() else {
        panic!("both packages must survive")
    };
    assert!(one.enabled());
    assert!(!two.enabled());
    let clashes = store.conflicts(two);
    assert_eq!(
        clashes
            .iter()
            .map(|c| (c.owner.name(), c.path))
            .collect::<Vec<_>>(),
        [
            ("z", "CAFE\u{301}.dll"),
            ("z", "Options/x"),
            ("z", "a.asi"),
            ("z", "b.asi"),
            ("z", "c.asi"),
            ("z", "d.asi"),
        ]
    );
    let active = view(&fixture, &build);
    assert_eq!(fs::read(active.join("A.asi")).unwrap(), b"first");
    assert!(!active.join("free.dll").try_exists().unwrap());
    assert_eq!(
        fs::read(two.folder(&fixture.data).join("a.asi")).unwrap(),
        b"next"
    );
    assert!(matches!(
        mods::set_enabled(&fixture.data, two, true),
        Err(Error::Conflict)
    ));
    let off = mods::set_enabled(&fixture.data, one, false).unwrap();
    mods::set_enabled(&fixture.data, two, true).unwrap();
    mods::remove(&fixture.data, &off.installed()[0]).unwrap();
    assert_eq!(
        fs::read(view(&fixture, &build).join("a.asi")).unwrap(),
        b"next"
    );
    assert_eq!(fs::read(active.join("Options/x")).unwrap(), b"next");
    assert!(!active.join("A.asi").try_exists().unwrap());
}

#[test]
fn a_busy_or_unreadable_lock_blocks_changes_and_preparation() {
    let fixture = Fixture::new();
    let build = build(&fixture, "square", "square.exe");
    let file = write(&fixture.root, "one.dll", b"one");
    let store = fixture.add(&file);
    let installed = &store.installed()[0];
    let view = view(&fixture, &build);
    let lock = fixture.data.path().join("game.lock");
    let held = fs::File::open(&lock).unwrap();
    held.try_lock().unwrap();
    assert!(matches!(
        mods::remove(&fixture.data, installed),
        Err(Error::Busy)
    ));
    assert!(matches!(
        mods::set_enabled(&fixture.data, installed, false),
        Err(Error::Busy)
    ));
    assert!(matches!(
        prepare(&fixture, &build),
        Err(SetupError::Mods(Error::Busy))
    ));
    drop(held);
    fs::remove_file(&lock).unwrap();
    fs::create_dir_all(lock).unwrap();
    assert!(matches!(
        mods::remove(&fixture.data, installed),
        Err(Error::GameState(_))
    ));
    assert!(matches!(
        prepare(&fixture, &build),
        Err(SetupError::Mods(Error::GameState(_)))
    ));
    assert_eq!(fixture.store(), store);
    assert_eq!(fs::read(view.join("one.dll")).unwrap(), b"one");
}

#[test]
fn a_replacement_data_folder_cannot_receive_a_prepared_build() {
    let fixture = Fixture::new();
    let mut build = build(&fixture, "plain", "beam.exe");
    let folder = fixture.data.path();
    let previous = fixture.root.join("previous");
    fs::rename(folder, &previous).unwrap();
    fs::create_dir_all(folder).unwrap();
    build.root = previous.join("tools/build-plain/v1/files");
    let sdl = previous.join("tools/controller");
    write(&sdl, "SDL3.dll", b"controller");
    assert!(matches!(
        setup::prepare_build(&fixture.data, &build, &sdl),
        Err(SetupError::Mods(Error::GameState(_)))
    ));
    assert_eq!(names(folder), Vec::<String>::new());
}

#[test]
fn a_build_with_its_own_mod_keeps_it_when_the_active_set_changes() {
    let fixture = Fixture::new();
    let build = build(&fixture, "angular", "bin/runner.exe");
    let owned = write(&build.root, "bin/mods/owned.dll", b"original");
    let store = fixture.add(&write(&fixture.root, "extra.asi", b"added"));
    let active = view(&fixture, &build);
    assert_eq!(names(&active), ["extra.asi", "owned.dll"]);
    assert_eq!(fs::read(active.join("owned.dll")).unwrap(), b"original");
    assert_eq!(fs::read(active.join("extra.asi")).unwrap(), b"added");
    mods::set_enabled(&fixture.data, &store.installed()[0], false).unwrap();
    assert_eq!(names(&view(&fixture, &build)), ["owned.dll"]);
    assert_eq!(fs::read(owned).unwrap(), b"original");
    let _collision = fixture.add(&write(&fixture.root, "other.asi", b"other"));
    let at_root = write(&build.root, "mods/Other.asi", b"root");
    assert!(matches!(
        prepare(&fixture, &build),
        Err(SetupError::Mods(Error::BuildConflict(_)))
    ));
    assert_eq!(fs::read(at_root).unwrap(), b"root");
}

#[test]
fn changing_only_the_loading_view_preserves_the_rest_of_each_prepared_build() {
    let fixture = Fixture::new();
    let flat = build(&fixture, "square", "square.exe");
    let nested = build(&fixture, "round", "bin/core.exe");
    write(&nested.root, "bin/mods/base.dll", b"base");
    let flat_view = view(&fixture, &flat);
    let nested_view = view(&fixture, &nested);
    let markers = [&flat_view, &nested_view].map(|path| {
        let marker = path.with_file_name("prepared.ini");
        fs::write(&marker, b"untouched").unwrap();
        marker
    });
    let mut store = fixture.add(&write(&fixture.root, "added.asi", b"added"));
    for enabled in [true, false, true] {
        if store.installed()[0].enabled() != enabled {
            store = mods::set_enabled(&fixture.data, &store.installed()[0], enabled).unwrap();
        }
        assert_eq!(view(&fixture, &flat), flat_view);
        assert_eq!(view(&fixture, &nested), nested_view);
        for marker in &markers {
            assert_eq!(fs::read(marker).unwrap(), b"untouched");
        }
        assert_eq!(fs::read(nested_view.join("base.dll")).unwrap(), b"base");
        for path in [&flat_view, &nested_view] {
            let added = path.join("added.asi");
            if enabled {
                assert_eq!(fs::read(added).unwrap(), b"added");
            } else {
                assert_eq!(
                    fs::symlink_metadata(added).unwrap_err().kind(),
                    std::io::ErrorKind::NotFound
                );
            }
        }
    }
}

#[test]
fn a_replaced_root_loading_folder_cannot_shadow_the_selected_nested_view() {
    let fixture = Fixture::new();
    let nested = build(&fixture, "round", "bin/core.exe");
    fixture.add(&write(&fixture.root, "leaf.dll", b"chosen"));
    let active = view(&fixture, &nested);
    assert_eq!(fs::read(active.join("leaf.dll")).unwrap(), b"chosen");
    let root = active.parent().unwrap().parent().unwrap();
    let other = write(root, "mods/leaf.dll", b"unexpected");
    prepare(&fixture, &nested).unwrap_err();
    assert_eq!(fs::read(other).unwrap(), b"unexpected");
    assert_eq!(fs::read(active.join("leaf.dll")).unwrap(), b"chosen");
}

#[test]
fn a_release_with_an_unclear_mods_entry_starts_whenever_no_mod_is_on() {
    let fixture = Fixture::new();
    let spelled = build(&fixture, "square", "square.exe");
    write(&spelled.root, "Mods/notes.ini", b"spelled");
    let file = build(&fixture, "round", "bin/core.exe");
    write(&file.root, "bin/mods", b"a file");
    let started = || {
        let exe = prepare(&fixture, &spelled).expect("start the first release");
        assert_eq!(fs::read(&exe).unwrap(), b"inert");
        assert_eq!(
            fs::read(exe.with_file_name("Mods").join("notes.ini")).unwrap(),
            b"spelled"
        );
        assert!(!exe.with_file_name("mods").try_exists().unwrap());
        assert_eq!(fs::read(view(&fixture, &file)).unwrap(), b"a file");
    };
    started();
    let store = fixture.add(&write(&fixture.root, "one.asi", b"one"));
    for (build, name) in [(&spelled, "Mods"), (&file, "mods")] {
        assert!(matches!(
            prepare(&fixture, build),
            Err(SetupError::Mods(Error::BuildConflict(taken))) if taken == name
        ));
    }
    let off = mods::set_enabled(&fixture.data, &store.installed()[0], false).unwrap();
    started();
    mods::remove(&fixture.data, &off.installed()[0]).unwrap();
    started();
}

#[test]
fn a_release_owned_mod_cannot_be_replaced_through_a_prepared_link() {
    let fixture = Fixture::new();
    let build = build(&fixture, "square", "square.exe");
    let owned = write(&build.root, "mods/one.dll", b"owned");
    assert_eq!(
        fs::read(view(&fixture, &build).join("one.dll")).unwrap(),
        b"owned"
    );
    fixture.add(&write(&fixture.root, "ONE.DLL", b"another"));
    assert!(matches!(
        prepare(&fixture, &build),
        Err(SetupError::Mods(Error::BuildConflict(_)))
    ));
    assert_eq!(fs::read(owned).unwrap(), b"owned");
}
