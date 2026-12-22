//! Installed bytes and the view beside the selected executable are different contracts.

#![cfg(target_os = "linux")]

mod layout;

use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use sixstar::engine::fetch::Cancel;
use sixstar::engine::mods::{self, Error, Store};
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
        let mut state = State::open(Folders {
            data: root.join("data"),
            config: root.join("config"),
        })
        .expect("open the settings");
        let exe = write(&root, "original/start.exe", b"MZ");
        state.settings_mut().game_folder = Some(root.join("original"));
        state.settings_mut().game_exe = Some(exe);
        Self {
            _root: folder,
            root,
            data: state.judge().expect("claim the data folder"),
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

fn write(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(path.parent().expect("a parent")).expect("make its folders");
    fs::write(&path, bytes).expect("write a file");
    path
}

fn prepared_view(data: &DataFolder, root: &Path) -> PathBuf {
    let sdl = data.path().join("tools/controller");
    if !sdl.try_exists().expect("look for controller support") {
        write(&sdl, "SDL3.dll", b"controller");
    }
    let release = root.join("release/files");
    write(&release, "square.exe", b"inert");
    let build = sixstar::engine::builds::Installed {
        id: "test".to_owned(),
        version: "v1".to_owned(),
        published: 1,
        root: release,
        executable: "square.exe".into(),
    };
    sixstar::engine::setup::prepare_build(data, &build, &sdl)
        .expect("prepare a build")
        .with_file_name("mods")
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
    let first = fixture.add(&write(&fixture.root, "first.dll", b"original"));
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
    assert!(matches!(
        mods::set_enabled(&fixture.data, item, false),
        Err(Error::Store)
    ));
    assert!(matches!(
        mods::remove(&fixture.data, item),
        Err(Error::Store)
    ));
    let chosen = mods::inspect(&second).unwrap();
    assert!(matches!(
        chosen.import(&fixture.data, &Cancel::default()),
        Err(Error::Store)
    ));
    assert_eq!(fixture.store(), first);
    assert_eq!(fs::read(moved.join("first.dll")).unwrap(), b"original");
    assert_eq!(fs::read(package.join("first.dll")).unwrap(), b"replaced");
    assert_eq!(fs::read_link(active.join("first.dll")).unwrap(), link);
    assert_eq!(fs::read_dir(&active).unwrap().count(), entries);
    assert_eq!(fs::read(view.join("first.dll")).unwrap(), b"replaced");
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
        Err(Error::Store)
    ));
    assert_eq!(fixture.store(), before);
    assert_eq!(fs::read(package.join("piece.dll")).unwrap(), b"sample");
    assert!(unrecorded.is_dir());
    assert_eq!(fs::read(view.join("piece.dll")).unwrap(), b"sample");
    assert_eq!(fs::read(active.join("piece.dll")).unwrap(), b"sample");
    fs::remove_dir(unrecorded).unwrap();
    assert_eq!(mods::remove(&fixture.data, item).unwrap(), Store::default());
    assert!(!package.try_exists().unwrap());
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
