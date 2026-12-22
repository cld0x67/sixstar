use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use sixstar::engine::builds::Installed;
use sixstar::engine::launch;
use sixstar::engine::mods::{self, Error, Store};
use sixstar::engine::setup::{self, SetupError};

use super::{Fixture, as_listed, index, source, write};

fn build(fixture: &Fixture, id: &str, exe: &str) -> Installed {
    let root = fixture
        .data
        .path()
        .join(format!("tools/build-{id}/v1/files"));
    write(&root, exe, b"inert");
    Installed {
        source: source(id),
        sha256: [0; 32].into(),
        id: id.to_owned(),
        version: "v1".to_owned(),
        published: 1,
        fraction: String::new(),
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

/// The way to use a mod before there was a page for them: beside the executable and at the root,
/// as a folder and as a file.
#[test]
fn a_mods_folder_made_by_hand_starts_whenever_no_mod_is_on() {
    for (id, exe, own) in [
        ("square", "square.exe", "mods/own.asi"),
        ("round", "bin/core.exe", "bin/mods/own.asi"),
        ("tall", "bin/core.exe", "mods/own.asi"),
        ("odd", "square.exe", "mods"),
    ] {
        let fixture = Fixture::new();
        let build = build(&fixture, id, exe);
        let started = prepare(&fixture, &build).unwrap();
        let ready = started
            .ancestors()
            .nth(Path::new(exe).components().count())
            .unwrap();
        let folder = match own.strip_suffix("/own.asi") {
            Some(folder) => {
                let folder = ready.join(folder);
                fs::create_dir_all(&folder).unwrap();
                assert_eq!(prepare(&fixture, &build).unwrap(), started);
                folder
            }
            None => ready.join(own),
        };
        let own = write(ready, own, b"own");
        assert_eq!(prepare(&fixture, &build).unwrap(), started);
        let store = fixture.add(&write(&fixture.root, "one.asi", b"one"));
        assert!(matches!(
            prepare(&fixture, &build),
            Err(SetupError::Mods(Error::OwnFolder(path))) if path == folder
        ));
        let off = mods::set_enabled(&fixture.data, &store.installed()[0], false).unwrap();
        assert_eq!(prepare(&fixture, &build).unwrap(), started);
        mods::remove(&fixture.data, &off.installed()[0]).unwrap();
        assert_eq!(prepare(&fixture, &build).unwrap(), started);
        assert_eq!(fs::read(&own).unwrap(), b"own");
        // Moved out of the way, it leaves the place to the mods of the page.
        fixture.add(&write(&fixture.root, "one.asi", b"one"));
        fs::rename(&folder, fixture.root.join("moved")).unwrap();
        assert_eq!(
            fs::read(view(&fixture, &build).join("one.asi")).unwrap(),
            b"one"
        );
    }
}

#[test]
fn an_empty_mods_folder_made_by_hand_gives_way_to_an_enabled_mod() {
    for (id, exe) in [("square", "square.exe"), ("round", "bin/core.exe")] {
        let fixture = Fixture::new();
        let build = build(&fixture, id, exe);
        fs::create_dir_all(view(&fixture, &build)).unwrap();
        fixture.add(&write(&fixture.root, "one.asi", b"one"));
        let view = view(&fixture, &build);
        assert_eq!(names(&view), ["one.asi"]);
        assert_eq!(fs::read(view.join("one.asi")).unwrap(), b"one");
    }
}

/// A link at the mods place a person made by hand, beside the executable or at the root: it
/// loads while no mod is on and stays as it is, and with a mod on Play names the conflict.
#[test]
fn a_mods_link_made_by_hand_starts_until_a_mod_is_on() {
    for (id, exe, path) in [
        ("square", "square.exe", "mods"),
        ("round", "bin/core.exe", "bin/mods"),
        ("tall", "bin/core.exe", "mods"),
    ] {
        let fixture = Fixture::new();
        let build = build(&fixture, id, exe);
        let started = prepare(&fixture, &build).unwrap();
        let ready = started
            .ancestors()
            .nth(Path::new(exe).components().count())
            .unwrap();
        let place = ready.join(path);
        let own = write(&fixture.root, "own/own.asi", b"own");
        let target = own.parent().unwrap();
        symlink(target, &place).unwrap();
        assert_eq!(prepare(&fixture, &build).unwrap(), started);
        assert_eq!(fs::read_link(&place).unwrap(), target.to_path_buf());
        assert_eq!(fs::read(&own).unwrap(), b"own");
        let store = fixture.add(&write(&fixture.root, "one.asi", b"one"));
        assert!(matches!(
            prepare(&fixture, &build),
            Err(SetupError::Mods(Error::OwnFolder(at))) if at == place
        ));
        let off = mods::set_enabled(&fixture.data, &store.installed()[0], false).unwrap();
        assert_eq!(prepare(&fixture, &build).unwrap(), started);
        assert_eq!(fs::read_link(&place).unwrap(), target.to_path_buf());
        assert_eq!(fs::read(&own).unwrap(), b"own");
        mods::set_enabled(&fixture.data, &off.installed()[0], true).unwrap();
        let moved = fixture.root.join("moved");
        fs::rename(&place, &moved).unwrap();
        assert_eq!(
            fs::read(view(&fixture, &build).join("one.asi")).unwrap(),
            b"one"
        );
        assert_eq!(fs::read(moved.join("own.asi")).unwrap(), b"own");
    }
}

/// The loading view is one folder for a release without mods of its own, reached through a link,
/// and a folder of the build's own for one that brings some.
#[test]
fn a_file_among_the_links_is_named_kept_and_leaves_nothing_behind_once_moved_out() {
    let fixture = Fixture::new();
    let plain = build(&fixture, "square", "square.exe");
    let with_own = build(&fixture, "round", "bin/core.exe");
    write(&with_own.root, "bin/mods/base.dll", b"base");
    let source = fixture.root.join("bundle");
    write(&source, "light.dll", b"light");
    write(&source, "prefs/main.ini", b"setting");
    let store = fixture.add(&source);
    let item = &store.installed()[0];
    let shared = view(&fixture, &plain);
    let together = view(&fixture, &with_own);
    let active = fixture.data.path().join("tools/.mods/current/active");
    let out = fixture.root.join("out");
    let is_refused = |build: &Installed, place: &Path| {
        let refused = prepare(&fixture, build);
        assert!(
            matches!(&refused, Err(SetupError::Mods(Error::Stray(path))) if path == place),
            "{}: {refused:?}",
            place.display()
        );
    };
    let is_whole = || {
        assert_eq!(view(&fixture, &plain), shared);
        assert_eq!(view(&fixture, &with_own), together);
        assert_eq!(names(&shared), ["light.dll", "prefs"]);
        assert_eq!(names(&together), ["base.dll", "light.dll", "prefs"]);
        for view in [&shared, &together] {
            assert_eq!(fs::read(view.join("light.dll")).unwrap(), b"light");
            assert_eq!(fs::read(view.join("prefs/main.ini")).unwrap(), b"setting");
        }
    };
    is_whole();
    for name in [
        "foo.log",
        "extra/deep.dll",
        "prefs/more.ini",
        "nul\u{202e}.txt",
    ] {
        let file = write(&shared, name, b"mine");
        let named = if name == "extra/deep.dll" {
            active.join("extra")
        } else {
            active.join(name)
        };
        is_refused(&plain, &named);
        is_refused(&with_own, &named);
        for change in [
            mods::set_enabled(&fixture.data, item, false),
            mods::remove(&fixture.data, item),
        ] {
            assert!(matches!(change, Err(Error::Stray(path)) if path == named));
        }
        assert_eq!(fixture.store(), store);
        assert_eq!(fs::read(file).unwrap(), b"mine");
        fs::rename(&named, &out).unwrap();
        is_whole();
        if out.is_dir() {
            fs::remove_dir_all(&out).unwrap();
        } else {
            fs::remove_file(&out).unwrap();
        }
    }
    // An editor that saves by renaming, a link under another name, and links that are gone.
    let link = active.join("light.dll");
    fs::remove_file(&link).unwrap();
    fs::write(&link, b"saved").unwrap();
    is_refused(&plain, &link);
    assert_eq!(fs::read(&link).unwrap(), b"saved");
    fs::rename(&link, &out).unwrap();
    is_whole();
    let renamed = active.join("light.off");
    fs::rename(&link, &renamed).unwrap();
    is_refused(&plain, &renamed);
    fs::rename(&renamed, &out).unwrap();
    is_whole();
    fs::remove_file(&link).unwrap();
    fs::remove_dir_all(active.join("prefs")).unwrap();
    is_whole();
    // Beside the build's own mod, which the shared view does not hold.
    let beside = write(&together, "bar.log", b"mine");
    is_refused(&with_own, &beside);
    assert_eq!(view(&fixture, &plain), shared);
    mods::set_enabled(&fixture.data, item, false).unwrap();
    is_refused(&with_own, &beside);
    assert_eq!(fs::read(&beside).unwrap(), b"mine");
    fs::rename(beside, out).unwrap();
    assert_eq!(names(&view(&fixture, &with_own)), ["base.dll"]);
}

#[test]
fn a_deleted_store_starts_without_mods_and_keeps_every_other_file() {
    for emptied in [false, true] {
        let fixture = Fixture::new();
        let plain = build(&fixture, "square", "square.exe");
        let with_own = build(&fixture, "round", "bin/core.exe");
        write(&with_own.root, "bin/mods/base.dll", b"base");
        let mod_file = write(&fixture.root, "one.asi", b"one");
        fixture.add(&mod_file);
        let shared = view(&fixture, &plain);
        let together = view(&fixture, &with_own);
        assert_eq!(names(&together), ["base.dll", "one.asi"]);
        let own = write(&together, "own.asi", b"own");
        let kept = write(shared.parent().unwrap(), "notes.txt", b"mine");
        let store = fixture.data.path().join("tools/.mods");
        fs::remove_dir_all(&store).unwrap();
        if emptied {
            fs::create_dir_all(&store).unwrap();
        }
        for _ in 0..2 {
            assert_eq!(
                fs::symlink_metadata(view(&fixture, &plain))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::NotFound
            );
            assert_eq!(names(&view(&fixture, &with_own)), ["base.dll", "own.asi"]);
            assert_eq!(fs::read(together.join("base.dll")).unwrap(), b"base");
            assert_eq!(fs::read(&own).unwrap(), b"own");
            assert_eq!(fs::read(&kept).unwrap(), b"mine");
        }
        assert_eq!(fixture.store(), Store::default());
        // The next mod loads again, once the file among the links is out of its way.
        fixture.add(&mod_file);
        assert_eq!(names(&view(&fixture, &plain)), ["one.asi"]);
        assert!(matches!(
            prepare(&fixture, &with_own),
            Err(SetupError::Mods(Error::Stray(path))) if path == own
        ));
        fs::rename(own, fixture.root.join("own.asi")).unwrap();
        assert_eq!(names(&view(&fixture, &with_own)), ["base.dll", "one.asi"]);
    }
}

/// What the refusal says works: with the folder deleted the build starts.
#[test]
fn a_damaged_store_refuses_a_start_until_it_is_deleted() {
    for damage in [
        "no index",
        "a broken index",
        "no view",
        "no current",
        "no records",
        "a file",
        "unreadable",
    ] {
        let fixture = Fixture::new();
        let build = build(&fixture, "square", "square.exe");
        fixture.add(&write(&fixture.root, "one.asi", b"one"));
        let place = view(&fixture, &build);
        let store = fixture.data.path().join("tools/.mods");
        let mode = |mode| fs::set_permissions(&store, fs::Permissions::from_mode(mode)).unwrap();
        match damage {
            "no index" => fs::remove_file(index(&fixture.data)).unwrap(),
            "a broken index" => fs::write(index(&fixture.data), b"{\"installed\":").unwrap(),
            "no view" => fs::remove_dir_all(store.join("current/active")).unwrap(),
            "no current" => fs::remove_dir_all(store.join("current")).unwrap(),
            "no records" => {
                fs::remove_dir_all(store.join("current")).unwrap();
                fs::remove_file(store.join(".established")).unwrap();
            }
            "a file" => {
                fs::remove_dir_all(&store).unwrap();
                fs::write(&store, b"mine").unwrap();
            }
            _ => mode(0),
        }
        for _ in 0..2 {
            let refused = prepare(&fixture, &build);
            assert!(
                match &refused {
                    Err(SetupError::Mods(Error::File(error))) =>
                        damage == "unreadable" && error.kind() == io::ErrorKind::PermissionDenied,
                    Err(SetupError::Mods(Error::Store)) => damage != "unreadable",
                    _ => false,
                },
                "{damage}: {refused:?}"
            );
            assert!(place.is_symlink(), "{damage}");
        }
        if damage == "a file" {
            assert_eq!(fs::read(&store).unwrap(), b"mine");
            fs::remove_file(&store).unwrap();
        } else {
            mode(0o755);
            fs::remove_dir_all(&store).unwrap();
        }
        assert_eq!(view(&fixture, &build), place);
        assert!(!place.is_symlink(), "{damage}");
    }
}

#[test]
fn a_hard_link_copy_of_the_data_folder_starts_and_changes_its_mods() {
    let fixture = Fixture::new();
    let first = build(&fixture, "square", "square.exe");
    fixture.add(&write(&fixture.root, "one.dll", b"one"));
    fixture.add(&write(&fixture.root, "two.dll", b"two"));
    as_listed(&fixture.data);
    fixture.add(&write(&fixture.root, "three.dll", b"three"));
    view(&fixture, &first);
    let original = fixture.data.path().to_owned();
    let fixture = fixture.on_a_hard_link_copy();
    let copied = build(&fixture, "square", "square.exe");
    assert!(!launch::is_running(fixture.data.path()).unwrap());
    let view_of = || view(&fixture, &copied);
    assert!(view_of().starts_with(fixture.root.join("copy")));
    assert_eq!(names(&view_of()), ["one.dll", "three.dll", "two.dll"]);
    let mut store = fixture.store();
    for index in [0, 1, 2] {
        let item = store.installed()[index].clone();
        store = mods::set_enabled(&fixture.data, &item, false).unwrap();
    }
    assert_eq!(names(&view_of()), Vec::<String>::new());
    let on = mods::set_enabled(&fixture.data, &store.installed()[0], true).unwrap();
    assert_eq!(fs::read(view_of().join("one.dll")).unwrap(), b"one");
    mods::remove(&fixture.data, &on.installed()[1]).unwrap();
    // The folder it was copied from kept every byte.
    let active = original.join("tools/.mods/current/active");
    assert_eq!(names(&active), ["one.dll", "three.dll", "two.dll"]);
    for name in ["one", "two", "three"] {
        let file = active.join(format!("{name}.dll"));
        assert_eq!(fs::read_to_string(file).unwrap(), name);
    }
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
