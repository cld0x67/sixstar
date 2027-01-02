//! Installed bytes and the view beside the selected executable are different contracts.

#![cfg(target_os = "linux")]

mod layout;

use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use sixstar::engine::fetch::{Cancel, Sha256};
use sixstar::engine::mods::{self, Error, Store};
use sixstar::engine::setup::SetupError;
use sixstar::engine::state::{DataFolder, Folders, State};

struct Fixture {
    _root: tempfile::TempDir,
    root: PathBuf,
    data: DataFolder,
}

impl Fixture {
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("private fixture");
        let root = folder.path().canonicalize().expect("resolve the fixture");
        Self {
            _root: folder,
            data: judged(&root, "data"),
            root,
        }
    }

    /// The same fixture with a copy of its data folder in place of it, as a backup made of hard
    /// links gives it: every file has a second name.
    fn on_a_hard_link_copy(self) -> Self {
        let Self {
            _root: folder,
            root,
            data,
        } = self;
        let from = data.path().to_owned();
        // One launcher at a time: the copy shares the lock's file.
        drop(data);
        link_all(&from, &root.join("copy"));
        Self {
            _root: folder,
            data: judged(&root, "copy"),
            root,
        }
    }

    fn add(&self, path: &Path) -> Store {
        let selection = mods::inspect(path).expect("inspect the mod");
        selection
            .import(&self.data, &Cancel::default())
            .expect("confirm the mod")
    }

    fn store(&self) -> Store {
        Store::read(self.data.path()).expect("reopen the store")
    }
}

fn judged(root: &Path, name: &str) -> DataFolder {
    let mut state = State::open(Folders {
        data: root.join(name),
        config: root.join(format!("config of {name}")),
    })
    .expect("open the settings");
    let exe = write(root, "original/start.exe", b"MZ");
    state.settings_mut().game_folder = Some(root.join("original"));
    state.settings_mut().game_exe = Some(exe);
    state.judge().expect("claim the data folder")
}

fn link_all(from: &Path, into: &Path) {
    fs::create_dir_all(into).expect("make a folder of the copy");
    for entry in fs::read_dir(from).expect("list a folder") {
        let path = entry.expect("an entry").path();
        let copy = into.join(path.file_name().expect("a name"));
        if path.is_symlink() || !path.is_dir() {
            fs::hard_link(&path, &copy).expect("give a file its second name");
        } else {
            link_all(&path, &copy);
        }
    }
}

/// The index of the store, which holds what each installed mod is.
fn index(data: &DataFolder) -> PathBuf {
    data.path().join("tools/.mods/current/installed.json")
}

/// Turns every local mod of the store into one of the signed list, which no test here can install.
fn as_listed(data: &DataFolder) -> Store {
    let text = fs::read_to_string(index(data)).expect("read the index");
    let listed = format!(
        r#""origin":{{"Listed":{{"id":"sample","package":"{}"}}}}"#,
        "0".repeat(64)
    );
    let changed = text.replace(r#""origin":"Local""#, &listed);
    assert_ne!(changed, text, "a local mod");
    fs::write(index(data), changed).expect("write the index");
    Store::read(data.path()).expect("reopen the store")
}

fn write(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(path.parent().expect("a parent")).expect("make its folders");
    fs::write(&path, bytes).expect("write a file");
    path
}

/// A source key of its own for each build of these tests, whose ids are shorter than a key.
fn source(id: &str) -> Sha256 {
    let mut key = [0; 32];
    key[..id.len()].copy_from_slice(id.as_bytes());
    key.into()
}

fn prepared_view(data: &DataFolder, root: &Path) -> PathBuf {
    prepared(data, root).expect("prepare a build")
}

/// The build and the controller library lie outside the data folder, whatever its `tools` is.
fn prepared(data: &DataFolder, root: &Path) -> Result<PathBuf, SetupError> {
    let sdl = root.join("controller");
    write(&sdl, "SDL3.dll", b"controller");
    let release = root.join("release/files");
    write(&release, "square.exe", b"inert");
    let build = sixstar::engine::builds::Installed {
        source: source("test"),
        sha256: [0; 32].into(),
        id: "test".to_owned(),
        version: "v1".to_owned(),
        published: 1,
        fraction: String::new(),
        root: release,
        executable: "square.exe".into(),
        damaged: false,
        rules: sixstar::engine::list::Rules::default(),
        direct3d: None,
        engine: sixstar::engine::list::Engine::Larp,
    };
    sixstar::engine::setup::prepare_build(data, &build, &sdl).map(|exe| exe.with_file_name("mods"))
}

#[test]
fn confirmation_is_bound_to_the_inspected_files_and_contents() {
    let fixture = Fixture::new();
    let folder = fixture.root.join("bundle");
    let file = write(&folder, "one.ASI", b"first");
    let chosen = mods::inspect(&folder).unwrap();
    assert_eq!(fixture.store(), Store::default());
    fs::write(&file, b"other").unwrap();
    assert!(matches!(
        chosen.import(&fixture.data, &Cancel::default()),
        Err(Error::Changed)
    ));
    let chosen = mods::inspect(&folder).unwrap();
    write(&folder, "more/extra.ini", b"extra");
    assert!(matches!(
        chosen.import(&fixture.data, &Cancel::default()),
        Err(Error::Changed)
    ));
    assert_eq!(fixture.store(), Store::default());
    let chosen = mods::inspect(&file).unwrap();
    fs::rename(&file, fixture.root.join("first-copy")).unwrap();
    fs::write(&file, b"other").unwrap();
    assert!(matches!(
        chosen.import(&fixture.data, &Cancel::default()),
        Err(Error::Changed)
    ));
    let chosen = mods::inspect(&file).unwrap();
    fs::rename(&file, fixture.root.join("moved")).unwrap();
    symlink(fixture.root.join("moved"), &file).unwrap();
    chosen
        .import(&fixture.data, &Cancel::default())
        .unwrap_err();
    assert_eq!(fixture.store(), Store::default());
}

/// A number behind a name takes the next one that is free, also where the person's own names hold
/// numbers already, and a name as long as a file's name may be stays one the store reads.
#[test]
fn a_local_mod_of_a_taken_name_gets_the_next_free_number() {
    let fixture = Fixture::new();
    for (place, name) in [("a", "kit (2)"), ("b", "kit"), ("c", "KIT"), ("d", "kit")] {
        write(&fixture.root, &format!("{place}/{name}/{place}.dll"), b"x");
        fixture.add(&fixture.root.join(place).join(name));
    }
    let long = format!("{}\u{e9}.asi", "l".repeat(249));
    assert_eq!(long.len(), 255);
    for place in ["e", "f"] {
        fixture.add(&write(&fixture.root, &format!("{place}/{long}"), b"x"));
    }
    let store = fixture.store();
    let names: Vec<&str> = store
        .installed()
        .iter()
        .map(mods::Installed::name)
        .collect();
    let cut = format!("{}\u{e9} (2)", "l".repeat(249));
    assert_eq!(
        names,
        ["kit (2)", "kit", "KIT (3)", "kit (4)", &long, &cut],
        "{names:?}"
    );
}

#[test]
fn a_selection_must_be_local_plain_and_loadable() {
    let fixture = Fixture::new();
    let folder = fixture.root.join("bundle");
    let companion = write(&folder, "extra.ini", b"extra");
    let nested = write(&folder, "more/extra.dll", b"library");
    for path in [
        &companion,
        &folder,
        Path::new("https://invalid.example/test.dll"),
    ] {
        mods::inspect(path).unwrap_err();
    }
    let linked = folder.join("one.asi");
    symlink(&nested, &linked).unwrap();
    mods::inspect(&linked).unwrap_err();
    mods::inspect(&folder).unwrap_err();
    fs::remove_file(&linked).unwrap();
    fs::hard_link(&nested, &linked).unwrap();
    mods::inspect(&linked).unwrap_err();
    fs::remove_file(&linked).unwrap();
    let socket = UnixListener::bind(&linked).unwrap();
    mods::inspect(&linked).unwrap_err();
    drop(socket);
    fs::remove_file(&linked).unwrap();
    write(&folder, "one.asi", b"plain");
    let alias = fixture.root.join("other");
    symlink(&folder, &alias).unwrap();
    mods::inspect(&alias.join("one.asi")).unwrap_err();
    mods::inspect(&folder.join("../bundle/one.asi")).unwrap_err();
    assert_eq!(fixture.store(), Store::default());
}

#[test]
fn ambiguous_components_and_disguised_names_never_reach_the_store() {
    let fixture = Fixture::new();
    let folder = fixture.root.join("bundle");
    write(&folder, "one.asi", b"plain");
    for path in [
        "dot.",
        "space ",
        "a:b",
        "a\\b",
        "NUL.dll",
        "conin$",
        "AUX",
        "COM1",
        "lPt9.ini",
        "com\u{b2}.txt",
        "con .dll",
        "hide\u{202e}txt",
        "hidden\u{2066}",
        "a\u{ad}b",
        "a\nb",
        "one.ASI",
        "ONE.asi",
    ] {
        let path = write(&folder, path, b"bad");
        mods::inspect(&folder).unwrap_err();
        fs::remove_file(path).unwrap();
    }
    let _selection = mods::inspect(&folder).unwrap();
    assert_eq!(fixture.store(), Store::default());
}

#[test]
fn local_limits_count_empty_folders_and_the_deepest_component() {
    let fixture = Fixture::new();
    let folder = fixture.root.join("many");
    write(&folder, "beam.dll", b"sample");
    for index in 0..4095 {
        fs::create_dir_all(folder.join(index.to_string())).unwrap();
    }
    assert_eq!(mods::inspect(&folder).unwrap().count(), 1);
    fs::create_dir_all(folder.join("extra")).unwrap();
    assert!(matches!(mods::inspect(&folder), Err(Error::Limit)));
    let nested = fixture.root.join("deep");
    write(&nested, "beam.dll", b"sample");
    let limit = nested.join("a/1/2/3/4/5/6/7/8/9/a/b/c/d/e/f");
    fs::create_dir_all(&limit).unwrap();
    assert_eq!(mods::inspect(&nested).unwrap().count(), 1);
    write(&limit, "extra", b"one too deep");
    assert!(matches!(mods::inspect(&nested), Err(Error::Limit)));
    assert_eq!(fixture.store(), Store::default());
}

#[test]
fn local_byte_limits_count_single_files_and_the_whole_selection() {
    let fixture = Fixture::new();
    let folder = fixture.root.join("limits");
    fs::create_dir_all(&folder).unwrap();
    let single = folder.join("large.dll");
    let file = fs::File::create_new(&single).unwrap();
    file.set_len(134_217_729).unwrap();
    assert!(matches!(mods::inspect(&single), Err(Error::Limit)));
    file.set_len(134_217_728).unwrap();
    assert_eq!(mods::inspect(&single).unwrap().count(), 1);
    for name in ["two", "three", "four"] {
        fs::File::create_new(folder.join(name))
            .unwrap()
            .set_len(134_217_728)
            .unwrap();
    }
    assert_eq!(mods::inspect(&folder).unwrap().count(), 4);
    write(&folder, "extra", b"x");
    assert!(matches!(mods::inspect(&folder), Err(Error::Limit)));
    assert_eq!(fixture.store(), Store::default());
}

#[test]
fn held_or_uncertain_game_lock_prevents_even_the_first_install() {
    let fixture = Fixture::new();
    let file = write(&fixture.root, "one.dll", b"one");
    let lock = fixture.data.path().join("game.lock");
    let held = fs::File::create_new(&lock).unwrap();
    held.try_lock().unwrap();
    let add = || {
        mods::inspect(&file)
            .unwrap()
            .import(&fixture.data, &Cancel::default())
    };
    assert!(matches!(add(), Err(Error::Busy)));
    drop(held);
    fs::remove_file(&lock).unwrap();
    symlink(fixture.root.join("absent"), &lock).unwrap();
    assert!(matches!(add(), Err(Error::GameState(_))));
    assert!(!fixture.root.join("absent").try_exists().unwrap());
    assert!(!fixture.data.path().join("tools").try_exists().unwrap());
}

#[test]
fn replacing_the_claimed_folder_does_not_redirect_confirmation() {
    let fixture = Fixture::new();
    let file = write(&fixture.root, "one.dll", b"one");
    let chosen = mods::inspect(&file).unwrap();
    let data = fixture.data.path();
    let moved = fixture.root.join("previous");
    fs::rename(data, &moved).unwrap();
    fs::create_dir_all(data).unwrap();
    assert!(matches!(
        chosen.import(&fixture.data, &Cancel::default()),
        Err(Error::GameState(_))
    ));
    assert_eq!(fs::read_dir(data).unwrap().count(), 0);
    assert!(!moved.join("tools").try_exists().unwrap());
    assert_eq!(fs::read(&file).unwrap(), b"one");
}

#[test]
fn a_replaced_payload_cannot_be_published_by_an_unrelated_change() {
    let fixture = Fixture::new();
    fixture.add(&write(&fixture.root, "first.dll", b"original"));
    let first = as_listed(&fixture.data);
    let second = write(&fixture.root, "second.dll", b"other");
    let item = &first.installed()[0];
    let package = item.folder(&fixture.data);
    let view = prepared_view(&fixture.data, &fixture.root);
    let active = fixture.data.path().join("tools/.mods/current/active");
    let link = fs::read_link(active.join("first.dll")).unwrap();
    let entries = fs::read_dir(&active).unwrap().count();
    assert_eq!(fs::read(view.join("first.dll")).unwrap(), b"original");
    let moved = fixture.root.join("saved");
    fs::rename(&package, &moved).unwrap();
    write(&package, "first.dll", b"replaced");
    let chosen = mods::inspect(&second).unwrap();
    assert!(matches!(
        chosen.import(&fixture.data, &Cancel::default()),
        Err(Error::Edited(name)) if name == "first.dll"
    ));
    assert!(matches!(
        prepared(&fixture.data, &fixture.root),
        Err(SetupError::Mods(Error::Edited(name))) if name == "first.dll"
    ));
    assert_eq!(fixture.store(), first);
    assert_eq!(fs::read(moved.join("first.dll")).unwrap(), b"original");
    assert_eq!(fs::read(package.join("first.dll")).unwrap(), b"replaced");
    assert_eq!(fs::read_link(active.join("first.dll")).unwrap(), link);
    assert_eq!(fs::read_dir(&active).unwrap().count(), entries);
    assert_eq!(fs::read(view.join("first.dll")).unwrap(), b"replaced");
    let off = mods::set_enabled(&fixture.data, item, false).unwrap();
    assert_eq!(prepared_view(&fixture.data, &fixture.root), view);
    assert_eq!(fs::read_dir(&view).unwrap().count(), 0);
    assert_eq!(fs::read(package.join("first.dll")).unwrap(), b"replaced");
    // Off, it is in nobody's way.
    let both = fixture.add(&second);
    assert_eq!(fs::read(view.join("second.dll")).unwrap(), b"other");
    let left = mods::remove(&fixture.data, &off.installed()[0]).unwrap();
    assert_eq!(left.installed(), &both.installed()[1..]);
    assert!(!package.try_exists().unwrap());
    assert_eq!(fs::read(moved.join("first.dll")).unwrap(), b"original");
}

/// Changed, emptied, grown and replaced by a new file of the same name.
#[test]
fn an_edited_mod_of_the_persons_own_loads_its_new_bytes_and_every_change_works() {
    for edit in ["small", "", "a longer text than before", "replaced"] {
        let fixture = Fixture::new();
        let source = fixture.root.join("bundle");
        write(&source, "one.asi", b"code");
        write(&source, "prefs/size.ini", b"old");
        let store = fixture.add(&source);
        let item = &store.installed()[0];
        let package = item.folder(&fixture.data);
        let view = prepared_view(&fixture.data, &fixture.root);
        // Through the start folder, as a person finds the files.
        for name in ["one.asi", "prefs/size.ini"] {
            if edit == "replaced" {
                fs::rename(package.join(name), fixture.root.join("aside")).unwrap();
                fs::write(package.join(name), edit).unwrap();
            } else {
                fs::write(view.join(name), edit).unwrap();
            }
        }
        let loads = || {
            assert_eq!(prepared_view(&fixture.data, &fixture.root), view);
            for name in ["one.asi", "prefs/size.ini"] {
                assert_eq!(fs::read_to_string(view.join(name)).unwrap(), edit);
            }
        };
        loads();
        // A file beside them is not loaded, and is none of the start's business.
        let beside = write(&package, "prefs/.size.ini.swp", b"swap");
        loads();
        assert!(!view.join("prefs/.size.ini.swp").try_exists().unwrap());
        fs::remove_file(beside).unwrap();
        let other = fixture.add(&write(&fixture.root, "other.dll", b"other"));
        loads();
        assert_eq!(fs::read(view.join("other.dll")).unwrap(), b"other");
        let off = mods::set_enabled(&fixture.data, &other.installed()[0], false).unwrap();
        prepared_view(&fixture.data, &fixture.root);
        assert!(!view.join("one.asi").try_exists().unwrap());
        mods::set_enabled(&fixture.data, &off.installed()[0], true).unwrap();
        loads();
        mods::remove(&fixture.data, item).unwrap();
        assert!(!package.try_exists().unwrap());
        assert_eq!(fs::read(source.join("one.asi")).unwrap(), b"code");
        fixture.add(&source);
        prepared_view(&fixture.data, &fixture.root);
        assert_eq!(fs::read(view.join("one.asi")).unwrap(), b"code");
    }
}

/// Deleted and renamed files, and the whole package deleted, for a mod of the person's own and a
/// listed one: the mod and its file are named, and off and gone it holds nobody up.
#[test]
fn a_mod_that_lost_a_file_is_named_and_can_be_switched_off_or_removed() {
    for listed in [false, true] {
        for loss in ["deleted", "renamed", "a folder", "the package"] {
            let fixture = Fixture::new();
            let source = fixture.root.join("bundle");
            write(&source, "one.asi", b"code");
            write(&source, "prefs/size.ini", b"small");
            let added = fixture.add(&source);
            let store = if listed {
                as_listed(&fixture.data)
            } else {
                added
            };
            let item = &store.installed()[0];
            let package = item.folder(&fixture.data);
            let view = prepared_view(&fixture.data, &fixture.root);
            let (lost, file) = match loss {
                "deleted" | "renamed" => (package.join("one.asi"), "one.asi"),
                "a folder" => (package.join("prefs"), "prefs/size.ini"),
                _ => (package.clone(), "one.asi"),
            };
            let saved = if loss == "renamed" {
                package.join("one.asi.off")
            } else {
                fixture.root.join("saved")
            };
            fs::rename(&lost, &saved).unwrap();
            let is_named = |error: Error| {
                assert!(
                    matches!(&error, Error::Missing { name, file: gone } if name == "bundle" && gone == file),
                    "{loss}: {error:?}"
                );
            };
            match prepared(&fixture.data, &fixture.root) {
                Err(SetupError::Mods(error)) => is_named(error),
                other => panic!("{loss}: {other:?}"),
            }
            let off = mods::set_enabled(&fixture.data, item, false).unwrap();
            let item = &off.installed()[0];
            assert_eq!(prepared_view(&fixture.data, &fixture.root), view);
            assert_eq!(fs::read_dir(&view).unwrap().count(), 0);
            is_named(mods::set_enabled(&fixture.data, item, true).unwrap_err());
            if loss == "renamed" {
                // The file under its new name is not the mod's any more.
                assert!(matches!(
                    mods::remove(&fixture.data, item),
                    Err(Error::Stray(path)) if path == saved
                ));
                fs::rename(&saved, fixture.root.join("saved")).unwrap();
            }
            assert_eq!(mods::remove(&fixture.data, item).unwrap(), Store::default());
            assert!(!package.try_exists().unwrap());
            assert!(fixture.root.join("saved").try_exists().unwrap());
            prepared_view(&fixture.data, &fixture.root);
            assert_eq!(fs::read_dir(&view).unwrap().count(), 0);
        }
    }
}

/// The index as the launcher of `e13b12f` wrote it: format 1 or without the number, without
/// `needs` and without a helper part.
fn old_index(text: &str, numbered: bool) -> String {
    let mut value: serde_json::Value = serde_json::from_str(text).unwrap();
    let object = value.as_object_mut().unwrap();
    object.remove("helpers");
    if numbered {
        object.insert("format".to_owned(), 1.into());
    } else {
        object.remove("format");
    }
    for item in object["installed"].as_array_mut().unwrap() {
        item.as_object_mut().unwrap().remove("needs");
    }
    value.to_string()
}

#[test]
fn an_index_of_a_newer_launcher_is_told_from_a_damaged_one() {
    let fixture = Fixture::new();
    let store = fixture.add(&write(&fixture.root, "one.dll", b"one"));
    let view = prepared_view(&fixture.data, &fixture.root);
    let text = fs::read_to_string(index(&fixture.data)).unwrap();
    assert!(text.starts_with(r#"{"format":2,"#), "{text}");
    let newer = text.replacen(r#""format":2"#, r#""format":3,"groups":[]"#, 1);
    let unknown = text.replacen(r#""format":2"#, r#""format":2,"groups":[]"#, 1);
    let nothing = text.replacen(r#""format":2"#, r#""format":0"#, 1);
    for (changed, is_newer) in [
        (newer.as_str(), true),
        (&unknown, false),
        (&nothing, false),
        ("", false),
        ("[1", false),
    ] {
        fs::write(index(&fixture.data), changed).unwrap();
        for error in [
            Store::read(fixture.data.path()).unwrap_err(),
            mods::remove(&fixture.data, &store.installed()[0]).unwrap_err(),
            match prepared(&fixture.data, &fixture.root) {
                Err(SetupError::Mods(error)) => error,
                other => panic!("{other:?}"),
            },
        ] {
            assert!(
                if is_newer {
                    matches!(error, Error::Newer)
                } else {
                    matches!(error, Error::Store)
                },
                "{changed}: {error:?}"
            );
        }
        assert_eq!(fs::read_to_string(index(&fixture.data)).unwrap(), changed);
    }
    // An index from before the number was written or of the first format still reads.
    for numbered in [false, true] {
        fs::write(index(&fixture.data), old_index(&text, numbered)).unwrap();
        assert_eq!(fixture.store(), store);
        prepared_view(&fixture.data, &fixture.root);
        assert_eq!(fs::read(view.join("one.dll")).unwrap(), b"one");
    }
}

/// Whether an error is the expected one and names this path.
type Named<'a> = &'a dyn Fn(&Error, &Path) -> bool;

/// Each way a link at `tools` can be wrong is refused for a start and a change alike, by the path
/// a person has to look at, and nothing is written behind it.
#[test]
fn a_tools_link_that_leads_to_no_folder_of_its_own_is_named() {
    let fixture = Fixture::new();
    let root = &fixture.root;
    let far = root.join("far");
    fs::create_dir_all(far.join("inner")).unwrap();
    let file = write(root, "file", b"a file");
    let game = fixture.data.path().join("game");
    fs::create_dir_all(&game).unwrap();
    let saves = fixture.data.path().join("save-store");
    fs::create_dir_all(&saves).unwrap();
    let link = fixture.data.path().join("tools");
    let mod_file = write(root, "one.dll", b"one");
    let lost = |error: &Error, path: &Path| matches!(error, Error::LostTools { link: at, target } if *at == link && target == path);
    let linked = |error: &Error, path: &Path| matches!(error, Error::Linked(at) if at == path);
    let taken = |error: &Error, path: &Path| matches!(error, Error::TakenTools(at) if at == path);
    let cases: [(PathBuf, PathBuf, Named<'_>); 7] = [
        (root.join("absent"), root.join("absent"), &lost),
        (file.clone(), file.clone(), &lost),
        (link.clone(), link.clone(), &linked),
        (root.join("original"), root.join("original"), &taken),
        (game.clone(), game, &taken),
        (saves.clone(), saves, &taken),
        (
            root.join("config of data"),
            root.join("config of data"),
            &taken,
        ),
    ];
    // But for what `prepared` itself lays out.
    let seen = || {
        let mut found = entries(root);
        found.retain(|path| {
            !path.starts_with(root.join("controller")) && !path.starts_with(root.join("release"))
        });
        found
    };
    for (target, named, is_named) in cases {
        symlink(&target, &link).unwrap();
        let before = seen();
        let chosen = mods::inspect(&mod_file).unwrap();
        let refused = [
            chosen
                .import(&fixture.data, &Cancel::default())
                .unwrap_err(),
            match prepared(&fixture.data, root) {
                Err(SetupError::Mods(error)) => error,
                other => panic!("{}: {other:?}", target.display()),
            },
        ];
        for error in refused {
            assert!(is_named(&error, &named), "{}: {error:?}", target.display());
        }
        assert_eq!(seen(), before, "{}", target.display());
        fs::remove_file(&link).unwrap();
    }
    assert_eq!(fs::read(file).unwrap(), b"a file");
    // A loop going through another link names the link at `tools`.
    let back = root.join("back");
    symlink(&link, &back).unwrap();
    symlink(&back, &link).unwrap();
    let chosen = mods::inspect(&mod_file).unwrap();
    for error in [
        chosen
            .import(&fixture.data, &Cancel::default())
            .unwrap_err(),
        match prepared(&fixture.data, root) {
            Err(SetupError::Mods(error)) => error,
            other => panic!("a loop: {other:?}"),
        },
    ] {
        assert!(linked(&error, &link), "{error:?}");
    }
    fs::remove_file(&back).unwrap();
    fs::remove_file(&link).unwrap();
    // Pointed at a folder of its own again, by a path below the data folder's own parent.
    symlink("../far/inner", &link).unwrap();
    fixture.add(&mod_file);
    let view = prepared_view(&fixture.data, root);
    assert!(view.starts_with(far.join("inner")));
    assert_eq!(fs::read(view.join("one.dll")).unwrap(), b"one");
}

/// The way from `tools` may go through a link to a link and through a linked folder above the
/// target; the folder it ends in is held for the operation, between operations too.
#[test]
fn a_tools_link_through_more_links_is_followed_once_and_held() {
    for (through, inner) in [
        ("a link to a link", None),
        ("a linked folder above the target", Some("inner")),
    ] {
        let fixture = Fixture::new();
        let root = &fixture.root;
        let far = root.join("far");
        fs::create_dir_all(far.join("inner")).unwrap();
        let hop = root.join("hop");
        symlink(&far, &hop).unwrap();
        let link = fixture.data.path().join("tools");
        let place = match inner {
            None => {
                symlink(&hop, &link).unwrap();
                far
            }
            Some(inner) => {
                symlink(hop.join(inner), &link).unwrap();
                far.join(inner)
            }
        };
        let mod_file = write(root, "one.dll", b"one");
        fixture.add(&mod_file);
        let view = prepared_view(&fixture.data, root);
        assert!(view.starts_with(&place), "{through}: {}", view.display());
        assert_eq!(fs::read(view.join("one.dll")).unwrap(), b"one");
        assert_eq!(
            fs::read_link(&view).unwrap(),
            fixture.data.path().join("game/mods"),
            "{through}"
        );
        assert_eq!(
            mods::remove(&fixture.data, &fixture.store().installed()[0]).unwrap(),
            Store::default()
        );
        assert_eq!(fixture.store(), Store::default());
    }
    // A link in the middle moved to another folder between two operations: only the store at
    // the new final folder counts, and the old one stays as it was.
    let fixture = Fixture::new();
    let root = &fixture.root;
    let far = root.join("far");
    let second = root.join("second");
    for folder in [&far, &second] {
        fs::create_dir_all(folder).unwrap();
    }
    let hop = root.join("hop");
    symlink(&far, &hop).unwrap();
    symlink(&hop, fixture.data.path().join("tools")).unwrap();
    let mod_file = write(root, "one.dll", b"one");
    let kept = fixture.add(&mod_file);
    assert_eq!(kept.installed().len(), 1);
    let view = prepared_view(&fixture.data, root);
    assert!(view.starts_with(&far));
    assert_eq!(fs::read(view.join("one.dll")).unwrap(), b"one");
    let untouched = entries(&far);
    fs::remove_file(&hop).unwrap();
    symlink(&second, &hop).unwrap();
    assert_eq!(fixture.store(), Store::default());
    let on = fixture.add(&mod_file);
    assert_eq!(on.installed().len(), 1);
    let view = prepared_view(&fixture.data, root);
    assert!(view.starts_with(&second));
    assert_eq!(fs::read(view.join("one.dll")).unwrap(), b"one");
    assert_eq!(
        fs::read_link(&view).unwrap(),
        fixture.data.path().join("game/mods")
    );
    assert_eq!(entries(&far), untouched);
    assert_eq!(
        mods::remove(&fixture.data, &on.installed()[0]).unwrap(),
        Store::default()
    );
    assert_eq!(fixture.store(), Store::default());
}

/// Everything below a folder, by its path.
fn entries(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![folder.to_owned()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(folder).expect("list a folder") {
            let path = entry.expect("an entry").path();
            if !path.is_symlink() && path.is_dir() {
                pending.push(path.clone());
            }
            found.push(path);
        }
    }
    found.sort();
    found
}

/// The way through links at `tools` is followed; each part of the store that is a link is refused.
#[test]
fn a_link_in_the_store_or_in_a_mod_is_named_also_behind_a_linked_tools_folder() {
    for behind_a_link in [false, true] {
        for part in [
            "",
            "current",
            "current/active",
            "package",
            "package/one.dll",
        ] {
            let fixture = Fixture::new();
            let tools = if behind_a_link {
                let far = fixture.root.join("far");
                fs::create_dir_all(&far).unwrap();
                symlink(&far, fixture.data.path().join("tools")).unwrap();
                far
            } else {
                fixture.data.path().join("tools")
            };
            let store = fixture.add(&write(&fixture.root, "one.dll", b"one"));
            let view = prepared_view(&fixture.data, &fixture.root);
            let slot = store.installed()[0].folder(&fixture.data);
            let slot = slot.file_name().unwrap().to_str().unwrap();
            let place = match part {
                "" => tools.join(".mods"),
                part => tools.join(".mods").join(part.replace("package", slot)),
            };
            let moved = fixture.root.join("moved");
            fs::rename(&place, &moved).unwrap();
            symlink(&moved, &place).unwrap();
            let refused = prepared(&fixture.data, &fixture.root);
            assert!(
                matches!(&refused, Err(SetupError::Mods(Error::Linked(path))) if *path == place),
                "{part}: {refused:?}"
            );
            assert_eq!(fs::read_link(&place).unwrap(), moved);
            fs::remove_file(&place).unwrap();
            fs::rename(&moved, &place).unwrap();
            assert_eq!(prepared_view(&fixture.data, &fixture.root), view);
            assert_eq!(fs::read(view.join("one.dll")).unwrap(), b"one");
        }
    }
}

#[test]
fn a_removal_that_cannot_clear_the_package_keeps_the_copy_and_record() {
    let fixture = Fixture::new();
    let before = fixture.add(&write(&fixture.root, "piece.dll", b"sample"));
    let item = &before.installed()[0];
    let package = item.folder(&fixture.data);
    let view = prepared_view(&fixture.data, &fixture.root);
    let active = fixture.data.path().join("tools/.mods/current/active");
    assert_eq!(fs::read(view.join("piece.dll")).unwrap(), b"sample");
    assert_eq!(fs::read(active.join("piece.dll")).unwrap(), b"sample");
    let unrecorded = package.join("other");
    fs::create_dir_all(&unrecorded).unwrap();
    assert!(matches!(
        mods::remove(&fixture.data, item),
        Err(Error::Stray(path)) if path == unrecorded
    ));
    assert_eq!(fixture.store(), before);
    assert_eq!(fs::read(package.join("piece.dll")).unwrap(), b"sample");
    assert!(unrecorded.is_dir());
    assert_eq!(fs::read(view.join("piece.dll")).unwrap(), b"sample");
    assert_eq!(fs::read(active.join("piece.dll")).unwrap(), b"sample");
    fs::remove_dir(unrecorded).unwrap();
    assert_eq!(mods::remove(&fixture.data, item).unwrap(), Store::default());
    assert!(!package.try_exists().unwrap());
    let view = prepared_view(&fixture.data, &fixture.root);
    assert_eq!(fs::read_dir(view).unwrap().count(), 0);
    assert_eq!(fs::read_dir(active).unwrap().count(), 0);
}

#[test]
fn a_link_in_the_destination_never_publishes_to_the_originals() {
    let fixture = Fixture::new();
    let file = write(&fixture.root, "one.dll", b"one");
    let original = fixture.root.join("original");
    for name in ["tools", "tools/.mods"] {
        let link = fixture.data.path().join(name);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&original, &link).unwrap();
        mods::inspect(&file)
            .unwrap()
            .import(&fixture.data, &Cancel::default())
            .unwrap_err();
        assert_eq!(fs::read_dir(&original).unwrap().count(), 1);
        assert_eq!(fs::read(original.join("start.exe")).unwrap(), b"MZ");
        fs::remove_file(link).unwrap();
    }
}

fn with_listed_origin(index: &Path, origins: &[(usize, &str, String)], numbered: bool) {
    let text = fs::read_to_string(index).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    for (at, id, package) in origins {
        value["installed"][*at]["origin"] = serde_json::json!({
            "Listed": {"id": id, "package": package}
        });
    }
    fs::write(index, old_index(&value.to_string(), numbered)).unwrap();
}

#[test]
fn records_of_the_old_launcher_read_work_and_write_the_new_format() {
    let fixture = Fixture::new();
    fixture.add(&write(&fixture.root, "first.dll", b"first"));
    let index_path = index(&fixture.data);
    with_listed_origin(&index_path, &[(0, "sample", "0".repeat(64))], true);
    let store = fixture.add(&write(&fixture.root, "second.dll", b"second"));
    let listed = store.installed()[0].clone();
    let local = store.installed()[1].clone();
    assert_eq!(listed.id(), Some("sample"));
    assert_eq!(local.id(), None);
    let store = mods::set_enabled(&fixture.data, &listed, false).unwrap();
    assert!(!store.installed()[0].enabled());
    assert!(store.installed()[1].enabled());
    let text = fs::read_to_string(&index_path).unwrap();
    assert!(text.starts_with(r#"{"format":2,"#), "{text}");
    let view = prepared_view(&fixture.data, &fixture.root);
    assert_eq!(fs::read(view.join("second.dll")).unwrap(), b"second");
    assert!(!view.join("first.dll").try_exists().unwrap());
    let mut text = text;
    for numbered in [false, true] {
        fs::write(&index_path, old_index(&text, numbered)).unwrap();
        let read = fixture.store();
        assert_eq!(read, store);
        let listed = read.installed()[0].clone();
        let on = mods::set_enabled(&fixture.data, &listed, true).unwrap();
        assert!(on.installed().iter().all(mods::Installed::enabled));
        let view = prepared_view(&fixture.data, &fixture.root);
        assert_eq!(fs::read(view.join("first.dll")).unwrap(), b"first");
        assert_eq!(fs::read(view.join("second.dll")).unwrap(), b"second");
        let written = fs::read_to_string(&index_path).unwrap();
        assert!(written.starts_with(r#"{"format":2,"#), "{written}");
        assert!(written.contains(r#","helpers":[]"#), "{written}");
        let listed = on.installed()[0].clone();
        let back = mods::set_enabled(&fixture.data, &listed, false).unwrap();
        assert_eq!(back, store);
        text = fs::read_to_string(&index_path).unwrap();
    }

    // Two listed items of one id: the enabled one is the card, else the later one, and the other
    // stays a card of its own that can be removed.
    let fixture = Fixture::new();
    fixture.add(&write(&fixture.root, "one.dll", b"one"));
    let both = fixture.add(&write(&fixture.root, "two.dll", b"two"));
    let second = both.installed()[1].clone();
    mods::set_enabled(&fixture.data, &second, false).unwrap();
    let index_path = index(&fixture.data);
    with_listed_origin(
        &index_path,
        &[(0, "sample", "1".repeat(64)), (1, "sample", "2".repeat(64))],
        true,
    );
    let store = fixture.store();
    assert_eq!(store.installed().len(), 2);
    let card = store.listed("sample").unwrap();
    assert_eq!(*card, store.installed()[0]);
    assert!(card.enabled());
    let card = card.clone();
    let off = mods::set_enabled(&fixture.data, &card, false).unwrap();
    let later = off.listed("sample").unwrap();
    assert_eq!(*later, off.installed()[1]);
    let later = later.clone();
    let removed = mods::remove(&fixture.data, &later).unwrap();
    assert_eq!(removed.installed().len(), 1);
    assert_eq!(removed.installed()[0].name(), "one.dll");
    assert_eq!(removed.installed()[0].id(), Some("sample"));
    assert!(!removed.installed()[0].enabled());
    let written = fs::read_to_string(&index_path).unwrap();
    assert!(written.starts_with(r#"{"format":2,"#), "{written}");
}
