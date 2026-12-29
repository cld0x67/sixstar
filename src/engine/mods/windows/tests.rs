//! What only Windows does to the store: files that other programs hold, junctions, its records in
//! one file and the lists beside its packages. The rules both systems share are tested with the
//! downloads.

use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use aws_lc_rs::digest;
use tempfile::TempDir;

use super::*;
use crate::engine::fetch::Conduct;
use crate::engine::list::{self, Kind, Mod, ModFile};
use crate::engine::state::{Folders, State, without_verbatim};
use crate::engine::test_server::Server;

/// Half of the second that the store waits for a file in use, and well past it.
const HALF: Duration = Duration::from_millis(500);

struct Fixture {
    _folder: TempDir,
    root: PathBuf,
    data: DataFolder,
}

impl Fixture {
    fn new() -> Self {
        let folder = TempDir::with_prefix("mods-").unwrap();
        let root = without_verbatim(folder.path().canonicalize().unwrap());
        let mut state = State::open(Folders {
            config: root.join("config"),
            data: root.join("data"),
        })
        .unwrap();
        state.settings_mut().game_folder = Some(root.join("originals"));
        state.settings_mut().game_exe = Some(root.join("originals").join("start.exe"));
        let data = state.judge().unwrap();
        Self {
            _folder: folder,
            root,
            data,
        }
    }

    fn write(&self, place: &str, text: &str) -> PathBuf {
        let path = place
            .split('/')
            .fold(self.root.clone(), |at, part| at.join(part));
        write(&path, text);
        path
    }

    /// Adds a mod of a code file and a settings file in a folder of its own.
    fn add(&self, name: &str) -> Store {
        self.write(&format!("{name}/{name}.asi"), name);
        self.write(&format!("{name}/prefs/{name}.ini"), "setting");
        self.import(&self.root.join(name)).unwrap()
    }

    fn import(&self, path: &Path) -> Result<Store, Error> {
        inspect(path)?.import(&self.data, &Cancel::default())
    }

    fn read(&self) -> Result<Store, Error> {
        Store::read(self.data.path())
    }

    fn active(&self) -> Result<bool, Error> {
        active(&Tools::find(self.data.path())?)
    }

    fn store(&self) -> PathBuf {
        self.data.path().join("tools").join(".mods-windows")
    }

    fn index(&self) -> PathBuf {
        self.store().join("installed.json")
    }

    fn package(&self, item: &Installed) -> PathBuf {
        self.store().join(item.slot())
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Everything below a folder with its bytes. A junction is named and not entered.
fn tree(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![folder.to_owned()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let (path, kind) = (entry.path(), entry.file_type().unwrap());
            if kind.is_symlink() {
                found.insert(path, b"a junction".to_vec());
            } else if kind.is_dir() {
                pending.push(path.clone());
                found.insert(path, b"a folder".to_vec());
            } else {
                found.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    found
}

/// Opens a file as another program that shares only this much of it.
fn hold(path: &Path, share: u32) -> File {
    OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(path)
        .unwrap()
}

/// `FILE_SHARE_READ`: an editor lets others read a file and not replace it.
const SHARE_READ: u32 = 1;

/// Takes some seconds: a file has to be held for longer than the store waits, once for each case.
#[test]
fn a_change_waits_for_a_held_file_and_then_names_it_or_leaves_it_for_the_next_change() {
    for share in [0, SHARE_READ] {
        let fixture = Fixture::new();
        let before = fixture.add("blue");
        let item = &before.installed()[0];
        let held = hold(&fixture.index(), share);
        let there = fs::read(fixture.package(item).join("blue.asi")).unwrap();
        let names = |fixture: &Fixture| -> Vec<PathBuf> {
            fs::read_dir(fixture.store())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect()
        };
        let listed = names(&fixture);
        let refused = set_enabled(&fixture.data, item, false);
        assert!(
            matches!(&refused, Err(Error::InUse(path)) if *path == fixture.index()),
            "{share}: {refused:?}"
        );
        assert_eq!(names(&fixture), listed);
        drop(held);
        assert_eq!(fixture.read().unwrap(), before);
        assert_eq!(there, b"blue");

        let held = hold(&fixture.index(), share);
        let holder = thread::spawn(move || {
            thread::sleep(HALF);
            drop(held);
        });
        let off = set_enabled(&fixture.data, item, false).unwrap();
        holder.join().unwrap();
        assert!(!off.installed()[0].enabled());
        assert_eq!(fixture.read().unwrap(), off);
    }

    let fixture = Fixture::new();
    fixture.add("green");
    let before = fixture.add("blue");
    let item = &before.installed()[1];
    let package = fixture.package(item);
    let file = package.join("blue.asi");
    let held = hold(&file, 0);
    let refused = fixture.active();
    assert!(
        matches!(&refused, Err(Error::InUse(path)) if *path == file),
        "{refused:?}"
    );
    let removed = remove(&fixture.data, item).unwrap();
    assert_eq!(removed.installed(), &before.installed()[..1]);
    assert_eq!(fixture.read().unwrap(), removed);
    assert!(package.is_dir());
    drop(held);
    set_enabled(&fixture.data, &removed.installed()[0], false).unwrap();
    assert!(!package.exists());
    assert!(!package.with_extension("json").exists());
}

/// A full disk at each write before the change: the store is as before, and the next try works.
#[test]
fn a_change_that_cannot_write_leaves_the_store_as_it_was() {
    for step in ["listed", "made", "packed", "written"] {
        let fixture = Fixture::new();
        let before = fixture.add("blue");
        let there = tree(&fixture.store());
        fixture.write("green.asi", "green");
        fault::fail_at(step);
        let refused = fixture.import(&fixture.root.join("green.asi"));
        assert!(
            matches!(&refused, Err(Error::File(error)) if error.kind() == ErrorKind::StorageFull),
            "{step}: {refused:?}"
        );
        assert!(tree(&fixture.store()) == there, "{step}");
        assert_eq!(fixture.read().unwrap(), before, "{step}");
        assert!(fixture.active().unwrap(), "{step}");
        let after = fixture.import(&fixture.root.join("green.asi")).unwrap();
        assert_eq!(after.installed().len(), 2, "{step}");
    }
}

/// Every byte a record names is on the disk before the record is, and so is the record before it
/// has its name.
#[test]
fn a_package_and_the_records_are_flushed() {
    let fixture = Fixture::new();
    let store = fixture.add("blue");
    let flushed = fetch::flushed::below(&fixture.package(&store.installed()[0]));
    assert_eq!(
        flushed,
        [
            PathBuf::from("blue.asi"),
            Path::new("prefs").join("blue.ini")
        ]
    );
    let records = fetch::flushed::below(&fixture.store());
    assert!(records.contains(&".installed.json.new".into()));
}

/// The person said yes to one file: other bytes in it, or another file under its name, are none.
#[test]
fn a_yes_counts_for_the_very_file_that_was_looked_at() {
    let fixture = Fixture::new();
    let file = fixture.write("one.asi", "first");
    let add = |choice: Selection| choice.import(&fixture.data, &Cancel::default());
    let choice = inspect(&file).unwrap();
    fs::write(&file, "other").unwrap();
    assert!(matches!(add(choice), Err(Error::Changed)));
    let choice = inspect(&file).unwrap();
    fs::rename(&file, fixture.root.join("moved")).unwrap();
    fs::write(&file, "other").unwrap();
    assert!(matches!(add(choice), Err(Error::Changed)));
    assert_eq!(fixture.read().unwrap(), Store::default());
    assert_eq!(add(inspect(&file).unwrap()).unwrap().installed().len(), 1);
}

#[test]
fn a_choice_that_is_a_junction_or_holds_one_is_refused_and_one_below_it_is_not() {
    let fixture = Fixture::new();
    let elsewhere = fixture.write("elsewhere/two.ini", "two");
    let elsewhere = elsewhere.parent().unwrap();
    let bundle = fixture.write("bundle/one.asi", "one");
    let inside = bundle.with_file_name("more");
    junction::create(elsewhere, &inside).unwrap();
    let itself = fixture.root.join("itself");
    junction::create(bundle.parent().unwrap(), &itself).unwrap();
    // As the chooser writes it, with `\\?\` before it.
    let chosen = fixture.root.canonicalize().unwrap();
    for (choice, named) in [("bundle", &inside), ("itself", &itself)] {
        let refused = fixture.import(&chosen.join(choice));
        assert!(
            matches!(&refused, Err(Error::Linked(path)) if path == named),
            "{refused:?}"
        );
    }
    let second = fixture.root.join("second.asi");
    fs::hard_link(&bundle, &second).unwrap();
    assert!(matches!(fixture.import(&second), Err(Error::Path)));
    assert!(!fixture.store().exists());

    fs::remove_file(&second).unwrap();
    fs::remove_dir(&inside).unwrap();
    // A link above the choice is followed.
    let store = fixture.import(&itself.join("one.asi")).unwrap();
    let package = fixture.package(&store.installed()[0]);
    assert_eq!(fs::read(package.join("one.asi")).unwrap(), b"one");
}

#[test]
fn a_choice_in_the_store_or_around_it_is_refused_however_its_path_is_written() {
    let fixture = Fixture::new();
    let store = fixture.add("blue");
    let package = fixture.package(&store.installed()[0]);
    let there = tree(&fixture.store());
    let tools = fixture.data.path().join("tools");
    write(&tools.join("beside.dll"), "a library");
    let way = fixture.root.join("way");
    junction::create(fixture.store(), &way).unwrap();
    for choice in [
        package.clone(),
        package.canonicalize().unwrap(),
        way.join(store.installed()[0].slot()),
        package.to_str().unwrap().to_uppercase().into(),
        package.join("blue.asi"),
        tools.clone(),
        tools.with_file_name("TOOLS"),
    ] {
        let refused = fixture.import(&choice);
        assert!(
            matches!(refused, Err(Error::Path)),
            "{}: {refused:?}",
            choice.display()
        );
    }
    assert_eq!(tree(&fixture.store()), there);
}

#[test]
fn the_store_of_linux_in_the_same_data_folder_is_neither_read_nor_changed() {
    let fixture = Fixture::new();
    let linux = [
        "data/tools/.mods/current/installed.json",
        "data/tools/.mods/pkg-abc123/one.asi",
        "data/game/mods/one.asi",
    ]
    .map(|place| fixture.write(place, "of the other system"));
    assert_eq!(fixture.read().unwrap(), Store::default());
    assert!(!fixture.active().unwrap());
    let store = fixture.add("blue");
    remove(&fixture.data, &store.installed()[0]).unwrap();
    for (folder, count) in [("tools/.mods", 4), ("game/mods", 1)] {
        assert_eq!(tree(&fixture.data.path().join(folder)).len(), count);
    }
    for file in linux {
        assert_eq!(fs::read(file).unwrap(), b"of the other system");
    }
}

#[test]
fn damaged_records_are_named_and_nothing_is_deleted() {
    let fixture = Fixture::new();
    let store = fixture.add("blue");
    let item = &store.installed()[0];
    let text = fs::read_to_string(fixture.index()).unwrap();
    let newer = text.replacen(r#""format":2"#, r#""format":3"#, 1);
    assert_ne!(newer, text);
    for (records, is_newer) in [
        (Some(&text[..text.len() / 2]), false),
        (Some(""), false),
        (None, false),
        (Some(&newer), true),
    ] {
        match records {
            Some(records) => fs::write(fixture.index(), records).unwrap(),
            None => fs::remove_file(fixture.index()).unwrap(),
        }
        let there = tree(&fixture.store());
        for refused in [
            fixture.read().map(drop),
            fixture.active().map(drop),
            fixture.import(&fixture.root.join("blue")).map(drop),
            set_enabled(&fixture.data, item, false).map(drop),
            remove(&fixture.data, item).map(drop),
        ] {
            let error = refused.unwrap_err();
            let is_right = if is_newer {
                matches!(error, Error::Newer)
            } else {
                matches!(error, Error::Store)
            };
            assert!(is_right, "{records:?}: {error:?}");
            assert!(error.to_string().contains(r"tools\.mods-windows"));
        }
        assert!(tree(&fixture.store()) == there, "{records:?}");
    }
    // Without a package there is nothing to lose, and without the folder neither.
    fs::remove_dir_all(fixture.package(item)).unwrap();
    fs::remove_file(fixture.index()).unwrap();
    assert_eq!(fixture.read().unwrap(), Store::default());
    fs::remove_dir_all(fixture.store()).unwrap();
    assert_eq!(fixture.read().unwrap(), Store::default());
    assert!(!fixture.active().unwrap());
    fixture.import(&fixture.root.join("blue")).unwrap();
}

/// A junction in the place of the store, of a package or of a folder in one: refused by its path,
/// and what it leads to stays, though it holds the very files the records name.
#[test]
fn a_junction_in_the_store_is_named_and_nothing_behind_it_is_touched() {
    for part in ["", "package", "package/prefs"] {
        let fixture = Fixture::new();
        let store = fixture.add("blue");
        let item = &store.installed()[0];
        let place = match part {
            "" => fixture.store(),
            "package" => fixture.package(item),
            _ => fixture.package(item).join("prefs"),
        };
        let moved = fixture.root.join("moved");
        fs::rename(&place, &moved).unwrap();
        junction::create(&moved, &place).unwrap();
        let there = tree(&moved);
        for refused in [
            fixture.active().map(drop),
            remove(&fixture.data, item).map(drop),
        ] {
            assert!(
                matches!(&refused, Err(Error::Linked(path)) if *path == place),
                "{part}: {refused:?}"
            );
        }
        if part.is_empty() {
            assert!(matches!(fixture.read(), Err(Error::Linked(path)) if path == place));
            fixture.import(&fixture.root.join("blue")).unwrap_err();
        }
        assert!(tree(&moved) == there, "{part}");
        assert!(fs::symlink_metadata(&place).unwrap().is_symlink());
    }
}

/// Of the packages no record names, a change deletes those that hold nothing but the files of
/// their list. A person's file, a junction or a missing list keeps the folder whole, and a list that
/// names a file elsewhere deletes nothing there.
#[test]
fn a_change_deletes_an_unnamed_package_only_when_it_holds_nothing_else() {
    let fixture = Fixture::new();
    let store = fixture.add("blue");
    let outside = fixture.write("outside/a.ini", "outside");
    let list = r#"{"one.asi":null,"prefs/a.ini":null}"#;
    let place = |name: &str| fixture.store().join(name);
    for name in [
        "pkg-whole",
        "pkg-edited",
        "pkg-short",
        "pkg-notes",
        "pkg-inner",
        "pkg-junction",
        "pkg-unlisted",
        "pkg-escaping",
    ] {
        write(&place(name).join("one.asi"), "one");
        write(&place(name).join("prefs").join("a.ini"), "a");
        write(&place(&format!("{name}.json")), list);
    }
    write(&place("pkg-edited").join("one.asi"), "other bytes");
    fs::remove_file(place("pkg-short").join("one.asi")).unwrap();
    write(&place("pkg-notes").join("notes.txt"), "mine");
    write(&place("pkg-inner").join("prefs").join("mine.ini"), "mine");
    fs::remove_dir_all(place("pkg-junction").join("prefs")).unwrap();
    junction::create(
        outside.parent().unwrap(),
        place("pkg-junction").join("prefs"),
    )
    .unwrap();
    fs::remove_file(place("pkg-unlisted.json")).unwrap();
    write(
        &place("pkg-escaping.json"),
        r#"{"one.asi":null,"prefs/a.ini":null,"../../../../outside/a.ini":null}"#,
    );
    write(&place("pkg-gone.json"), list);
    // What a download that was cut off leaves, and one with a file of the person's in it.
    let [cut, own] = ["1", "2"].map(|digit| place(&format!(".{}.work", digit.repeat(64))));
    for work in [&cut, &own] {
        write(&work.join("download"), "half");
        write(&work.join("source.json"), "{}");
    }
    write(&own.join("notes.txt"), "mine");
    let before = tree(&fixture.store());

    set_enabled(&fixture.data, &store.installed()[0], false).unwrap();

    let after = tree(&fixture.store());
    for gone in [
        "pkg-whole",
        "pkg-edited",
        "pkg-short",
        "pkg-escaping",
        "pkg-gone",
    ] {
        assert!(!place(gone).exists(), "{gone}");
        assert!(!place(&format!("{gone}.json")).exists(), "{gone}");
    }
    for kept in [
        "pkg-notes",
        "pkg-inner",
        "pkg-junction",
        "pkg-unlisted",
        store.installed()[0].slot(),
    ] {
        let of = |tree: &BTreeMap<PathBuf, Vec<u8>>| -> BTreeMap<PathBuf, Vec<u8>> {
            let entries = tree.iter().filter(|(path, _)| {
                path.starts_with(place(kept)) || **path == place(&format!("{kept}.json"))
            });
            entries
                .map(|(path, bytes)| (path.clone(), bytes.clone()))
                .collect()
        };
        assert!(!of(&before).is_empty());
        assert!(of(&after) == of(&before), "{kept}");
    }
    assert!(!cut.exists());
    assert_eq!(fs::read(own.join("notes.txt")).unwrap(), b"mine");
    assert_eq!(fs::read(outside).unwrap(), b"outside");
}

/// A data folder with a release beside it, for the starts that fill `game\mods-windows`.
struct Stage {
    _folder: Option<TempDir>,
    root: PathBuf,
    data: DataFolder,
    release: PathBuf,
    executable: PathBuf,
}

impl Stage {
    fn new() -> Self {
        let folder = TempDir::with_prefix("mods-game-").unwrap();
        let root = without_verbatim(folder.path().canonicalize().unwrap());
        Self::with_folder(&root, Some(folder))
    }

    fn open(root: &Path) -> Self {
        Self::with_folder(root, None)
    }

    fn with_folder(root: &Path, folder: Option<TempDir>) -> Self {
        let root = root.to_owned();
        let mut state = State::open(Folders {
            config: root.join("config"),
            data: root.join("data"),
        })
        .unwrap();
        state.settings_mut().game_folder = Some(root.join("originals"));
        state.settings_mut().game_exe = Some(root.join("originals").join("start.exe"));
        let data = state.judge().unwrap();
        let release = root.join("release");
        write(&release.join("bin").join("larp.exe"), "larp");
        Self {
            _folder: folder,
            root,
            data,
            release,
            executable: Path::new("bin").join("larp.exe"),
        }
    }

    fn start(&self) -> Result<(), Error> {
        let tools = Tools::find(self.data.path())?;
        let any_on = active(&tools)?;
        super::game::sync(&tools, &self.release, &self.executable, any_on)
    }

    fn game(&self) -> PathBuf {
        self.data.path().join("game")
    }

    fn mods(&self) -> PathBuf {
        self.game().join("mods-windows")
    }

    fn aside(&self) -> PathBuf {
        self.game().join("mods-windows-set-aside")
    }

    fn kept(&self) -> PathBuf {
        self.game().join("mods-windows-kept")
    }

    fn record(&self) -> PathBuf {
        self.data
            .path()
            .join("tools")
            .join(".mods-windows")
            .join("game-mods.json")
    }

    fn bundle(&self, name: &str, files: &[(&str, &str)]) -> Store {
        let source = self.root.join("bundles").join(name);
        for (path, text) in files {
            let path = path
                .split('/')
                .fold(source.clone(), |at, part| at.join(part));
            write(&path, text);
        }
        self.import(&source).unwrap()
    }

    fn import(&self, path: &Path) -> Result<Store, Error> {
        inspect(path)?.import(&self.data, &Cancel::default())
    }

    fn turn(&self, name: &str, on: bool) {
        let store = Store::read(self.data.path()).unwrap();
        let item = store
            .installed()
            .iter()
            .find(|item| item.name() == name)
            .unwrap();
        set_enabled(&self.data, item, on).unwrap();
    }

    fn drop_mod(&self, name: &str) {
        let store = Store::read(self.data.path()).unwrap();
        let item = store
            .installed()
            .iter()
            .find(|item| item.name() == name)
            .unwrap();
        remove(&self.data, item).unwrap();
    }

    fn package(&self, name: &str) -> PathBuf {
        let store = Store::read(self.data.path()).unwrap();
        let item = store
            .installed()
            .iter()
            .find(|item| item.name() == name)
            .unwrap();
        item.folder(&self.data)
    }

    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        walk_files(&self.mods(), "", &mut out);
        out
    }

    fn aside_names(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.aside()) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort_unstable();
        names
    }
}

fn walk_files(folder: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries {
        let entry = entry.unwrap();
        let path = entry.path();
        let found = fs::symlink_metadata(&path).unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        let key = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if found.file_type().is_symlink() {
            continue;
        }
        if found.is_dir() {
            walk_files(&path, &key, out);
        } else {
            out.insert(key, fs::read(&path).unwrap());
        }
    }
}

fn holds(folder: &Path, made: &[u8]) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return false;
    };
    for entry in entries {
        let entry = entry.unwrap();
        let path = entry.path();
        let found = fs::symlink_metadata(&path).unwrap();
        if found.file_type().is_symlink() {
            return true;
        }
        if found.is_dir() {
            if holds(&path, made) {
                return true;
            }
        } else if fs::read(&path).is_ok_and(|bytes| bytes == made) {
            return true;
        }
    }
    false
}

fn all_bytes(folder: &Path) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(folder) else {
        return out;
    };
    for entry in entries {
        let entry = entry.unwrap();
        let path = entry.path();
        let found = fs::symlink_metadata(&path).unwrap();
        if found.is_dir() {
            out.extend(all_bytes(&path));
        } else if found.is_file() {
            out.push(fs::read(&path).unwrap());
        }
    }
    out
}

fn assert_right(stage: &Stage, note: &[u8]) {
    let mut want = BTreeMap::new();
    want.insert("m.asi".to_owned(), b"code".to_vec());
    want.insert("m/data.txt".to_owned(), b"changed".to_vec());
    want.insert("m/note.txt".to_owned(), note.to_vec());
    want.insert("m/settings.ini".to_owned(), b"game".to_vec());
    assert_eq!(stage.files(), want);
}

fn interrupted(root: &Path, action: &str, point: &str) {
    let status = Command::new(env::current_exe().unwrap())
        .args([
            "engine::mods::tests::interrupted_game_sync",
            "--exact",
            "--ignored",
        ])
        .env("GAME_ROOT", root)
        .env("GAME_ACTION", action)
        .env("GAME_POINT", point)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73), "{action} at {point}");
}

#[test]
#[ignore = "started by the game folder interruption tests"]
fn interrupted_game_sync() {
    let root = PathBuf::from(env::var_os("GAME_ROOT").unwrap());
    let action = env::var("GAME_ACTION").unwrap();
    let point = env::var("GAME_POINT").unwrap();
    let stage = Stage::open(&root);
    super::game::fault::stop_at(point.clone(), 1);
    let ended = stage.start();
    panic!("{action}: the step {point} did not stop the start: {ended:?}");
}

fn damage(record: &Path, form: usize, good: &[u8]) {
    match form {
        0 => fs::write(record, &good[..good.len() / 2]).unwrap(),
        1 => fs::write(record, "").unwrap(),
        2 => fs::write(record, "{not json").unwrap(),
        3 => fs::remove_file(record).unwrap(),
        _ => {
            let text = String::from_utf8(good.to_vec()).unwrap();
            let newer = text.replacen(r#""format":1"#, r#""format":2"#, 1);
            assert_ne!(newer, text);
            fs::write(record, newer).unwrap();
        }
    }
}

/// Enabled mods, a needed helper and the release's own mods are loaded; a local file wins over a
/// helper's, and with none on the folder loses all of them.
#[test]
fn a_start_loads_enabled_mods_helpers_and_release_mods_and_nothing_else() {
    let stage = Stage::new();
    write(&stage.release.join("mods").join("own.asi"), "own");
    write(
        &stage.release.join("bin").join("mods").join("side.asi"),
        "side",
    );
    stage.bundle(
        "blue",
        &[("blue.asi", "blue"), ("blue/data.txt", "blue data")],
    );
    let bytes = b"shared";
    let server = Server::of(bytes);
    let hash: [u8; 32] = digest::digest(&digest::SHA256, bytes)
        .as_ref()
        .try_into()
        .unwrap();
    let address = server.address("release");
    let part = |installed: &str| ModFile {
        file: list::File {
            addresses: vec![address.clone()],
            kind: Kind::Plain,
            size: bytes.len() as u64,
            sha256: hash,
        },
        installed: vec![installed.to_owned()],
        within: None,
    };
    let entry = Mod {
        id: "alpha".to_owned(),
        name: "Alpha".to_owned(),
        line: "Alpha kit".to_owned(),
        licence: "MIT".to_owned(),
        credits: "Sample".to_owned(),
        group: None,
        maker: None,
        tested: false,
        needs: vec!["hook".to_owned()],
        files: vec![part("alpha.asi")],
    };
    let helper = list::Helper {
        id: "hook".to_owned(),
        name: "ViceHook".to_owned(),
        licence: "MIT".to_owned(),
        credits: "Sample".to_owned(),
        files: vec![part("ViceHook.dll")],
    };
    install_with(
        &Conduct::through(server.door),
        &stage.data,
        &entry,
        &[helper],
        &Cancel::default(),
        &mut |_| {},
    )
    .unwrap();
    stage.bundle(
        "localhook",
        &[("localhook.asi", "l"), ("ViceHook.dll", "local hook")],
    );

    let expected = |alpha: bool, hook: Option<&str>| {
        let mut want = BTreeMap::new();
        if alpha {
            want.insert("alpha.asi".to_owned(), b"shared".to_vec());
        }
        want.insert("blue.asi".to_owned(), b"blue".to_vec());
        want.insert("blue/data.txt".to_owned(), b"blue data".to_vec());
        want.insert("own.asi".to_owned(), b"own".to_vec());
        want.insert("side.asi".to_owned(), b"side".to_vec());
        if let Some(hook) = hook {
            want.insert("ViceHook.dll".to_owned(), hook.as_bytes().to_vec());
        }
        want
    };

    stage.start().unwrap();
    let mut both = expected(true, Some("local hook"));
    both.insert("localhook.asi".to_owned(), b"l".to_vec());
    assert_eq!(stage.files(), both);

    stage.turn("localhook", false);
    stage.start().unwrap();
    assert_eq!(stage.files(), expected(true, Some("shared")));

    stage.turn("Alpha", false);
    stage.start().unwrap();
    assert_eq!(stage.files(), expected(false, None));

    stage.turn("blue", false);
    stage.start().unwrap();
    assert!(stage.files().is_empty());
    assert_eq!(
        fs::read(stage.release.join("mods").join("own.asi")).unwrap(),
        b"own"
    );
}

/// A file the release's own mods and a mod both bring stops the start, as on Linux.
#[test]
fn a_file_the_release_mods_and_a_mod_both_bring_is_refused() {
    let stage = Stage::new();
    write(&stage.release.join("mods").join("own.asi"), "own");
    stage.bundle("mine", &[("OWN.ASI", "mine")]);
    let refused = stage.start();
    assert!(
        matches!(&refused, Err(Error::BuildConflict(name)) if name == "own.asi"),
        "{refused:?}"
    );
}

/// The game's settings and changed files stay over starts and over an update; an untouched file
/// takes the new version's bytes.
#[test]
fn settings_and_changed_files_survive_the_next_start_and_an_update() {
    for changed in [true, false] {
        let stage = Stage::new();
        stage.bundle(
            "kit",
            &[
                ("m.asi", "code-v1"),
                ("m/data.txt", "v1-data"),
                ("m/note.txt", "v1-note"),
            ],
        );
        stage.start().unwrap();
        write(&stage.mods().join("m/settings.ini"), "lang=zh");
        if changed {
            write(&stage.mods().join("m/data.txt"), "changed");
        }
        stage.start().unwrap();
        let package = stage.package("kit");
        write(&package.join("m.asi"), "code-v2");
        write(&package.join("m/data.txt"), "v2-data");
        write(&package.join("m/note.txt"), "v2-note");
        stage.start().unwrap();
        let mut want = BTreeMap::new();
        want.insert("m.asi".to_owned(), b"code-v2".to_vec());
        want.insert(
            "m/data.txt".to_owned(),
            if changed {
                b"changed".to_vec()
            } else {
                b"v2-data".to_vec()
            },
        );
        want.insert("m/note.txt".to_owned(), b"v2-note".to_vec());
        want.insert("m/settings.ini".to_owned(), b"lang=zh".to_vec());
        assert_eq!(stage.files(), want, "{changed}");
        stage.start().unwrap();
        assert_eq!(stage.files(), want, "{changed}");
    }
}

/// Code the game changed or wrote beside a mod's is set aside and replaced; an update of code
/// SixStar last put there sets nothing aside.
#[test]
fn the_game_changing_code_or_writing_code_beside_it_is_set_aside() {
    let stage = Stage::new();
    stage.bundle("m", &[("m.asi", "code"), ("m/data.txt", "v1")]);
    stage.start().unwrap();
    write(&stage.mods().join("m.asi"), "evil");
    write(&stage.mods().join("evil.asi"), "bad");
    stage.start().unwrap();
    let mut want = BTreeMap::new();
    want.insert("m.asi".to_owned(), b"code".to_vec());
    want.insert("m/data.txt".to_owned(), b"v1".to_vec());
    assert_eq!(stage.files(), want);
    assert_eq!(stage.aside_names(), ["evil.asi", "m.asi"]);
    assert_eq!(fs::read(stage.aside().join("m.asi")).unwrap(), b"evil");
    assert_eq!(fs::read(stage.aside().join("evil.asi")).unwrap(), b"bad");
    stage.start().unwrap();
    assert_eq!(stage.aside_names(), ["evil.asi", "m.asi"]);

    let stage = Stage::new();
    stage.bundle("m", &[("m.asi", "code"), ("m/data.txt", "v1")]);
    stage.start().unwrap();
    let package = stage.package("m");
    write(&package.join("m.asi"), "code-v2");
    stage.start().unwrap();
    assert_eq!(fs::read(stage.mods().join("m.asi")).unwrap(), b"code-v2");
    assert_eq!(stage.aside_names(), Vec::<String>::new());
}

/// Settings come back after the mod is off and on again, and after it is removed and added again
/// from another folder whose code files carry the same names.
#[test]
fn settings_come_back_after_the_mod_is_off_and_on_and_added_again() {
    let stage = Stage::new();
    let files = [
        ("m.asi", "code"),
        ("m/data.txt", "v1"),
        ("m/note.txt", "note"),
    ];
    stage.bundle("kit", &files);
    stage.start().unwrap();
    write(&stage.mods().join("m/settings.ini"), "saved");
    stage.turn("kit", false);
    stage.start().unwrap();
    assert_eq!(
        stage.files(),
        BTreeMap::from([("m/settings.ini".to_owned(), b"saved".to_vec())])
    );
    stage.turn("kit", true);
    stage.start().unwrap();
    assert_eq!(stage.files().len(), 4);
    stage.drop_mod("kit");
    stage.start().unwrap();
    assert_eq!(
        stage.files(),
        BTreeMap::from([("m/settings.ini".to_owned(), b"saved".to_vec())])
    );
    stage.bundle("kit-2", &files);
    stage.start().unwrap();
    let tree = stage.files();
    assert_eq!(
        tree.get("m/settings.ini").map(Vec::as_slice),
        Some(b"saved".as_slice())
    );
    assert_eq!(
        tree.get("m.asi").map(Vec::as_slice),
        Some(b"code".as_slice())
    );
}

/// A local mod is known by the names of its code files, not by the folder it was added from.
#[test]
fn a_local_mod_is_known_by_the_names_of_its_code_files() {
    for (code, old, new) in [
        ("kit.asi", "kit-1.0", "kit-1.1"),
        ("lib.dll", "dll-1.0", "dll-1.1"),
    ] {
        let stage = Stage::new();
        stage.bundle(old, &[(code, "code"), ("config.ini", "default")]);
        stage.start().unwrap();
        write(&stage.mods().join("config.ini"), "set");
        stage.drop_mod(old);
        stage.bundle(new, &[(code, "code"), ("config.ini", "default2")]);
        stage.start().unwrap();
        let mut want = BTreeMap::new();
        want.insert(code.to_owned(), b"code".to_vec());
        want.insert("config.ini".to_owned(), b"set".to_vec());
        assert_eq!(stage.files(), want, "{code}");
    }
}

/// A new version in other letters keeps the changed file under the new spelling; two mods in
/// other letters keep their own settings, found in `mods-windows-kept` under either spelling.
#[test]
fn a_new_version_and_another_mod_in_other_letters_keep_the_changed_files() {
    for (old, new) in [("m/Data.txt", "m/data.txt"), ("M/data.txt", "m/data.txt")] {
        let stage = Stage::new();
        stage.bundle("kit", &[("m.asi", "1"), (old, "v1 default")]);
        stage.start().unwrap();
        write(&stage.mods().join(old), "set");
        stage.drop_mod("kit");
        stage.bundle("kit2", &[("m.asi", "2"), (new, "v2 default")]);
        stage.start().unwrap();
        let mut want = BTreeMap::new();
        want.insert("m.asi".to_owned(), b"2".to_vec());
        want.insert(new.to_owned(), b"set".to_vec());
        assert_eq!(stage.files(), want, "{old} -> {new}");
    }

    let stage = Stage::new();
    stage.bundle("one", &[("one.asi", "1"), ("Config.ini", "one default")]);
    stage.start().unwrap();
    write(&stage.mods().join("Config.ini"), "one set");
    stage.turn("one", false);
    stage.bundle("two", &[("two.asi", "2"), ("config.ini", "two default")]);
    stage.start().unwrap();
    assert_eq!(
        fs::read(stage.mods().join("config.ini")).unwrap(),
        b"two default"
    );
    let kept = all_bytes(&stage.kept());
    assert!(kept.iter().any(|bytes| bytes == b"one set"), "{kept:?}");
    write(&stage.mods().join("config.ini"), "two set");
    stage.turn("two", false);
    stage.turn("one", true);
    stage.start().unwrap();
    let mut want = BTreeMap::new();
    want.insert("Config.ini".to_owned(), b"one set".to_vec());
    want.insert("one.asi".to_owned(), b"1".to_vec());
    assert_eq!(stage.files(), want);
    let kept = all_bytes(&stage.kept());
    assert!(kept.iter().any(|bytes| bytes == b"two set"), "{kept:?}");
    assert!(!kept.iter().any(|bytes| bytes == b"one set"), "{kept:?}");
}

/// The program ends at each durable step of a start: the next start ends in the right state and
/// no changed settings file is lost.
#[test]
fn a_kill_at_each_step_of_a_start_leaves_the_next_start_whole() {
    for (action, points) in [
        (
            "update",
            ["game_prepared", "game_marked", "game_written", "game_done"].as_slice(),
        ),
        ("respell", ["game_marked", "game_written"].as_slice()),
        ("off", ["game_written", "game_done"].as_slice()),
        ("stray", ["game_written"].as_slice()),
    ] {
        for point in points {
            let dir = TempDir::with_prefix("mods-game-").unwrap();
            let root = without_verbatim(dir.path().canonicalize().unwrap());
            {
                let stage = Stage::open(&root);
                if action == "respell" {
                    stage.bundle(
                        "kit",
                        &[
                            ("m.asi", "code"),
                            ("m/Data.txt", "v1-data"),
                            ("m/note.txt", "v1-note"),
                        ],
                    );
                    stage.start().unwrap();
                    write(&stage.mods().join("m/Data.txt"), "changed");
                    write(&stage.mods().join("m/settings.ini"), "game");
                    stage.drop_mod("kit");
                    stage.bundle(
                        "kit2",
                        &[
                            ("m.asi", "code"),
                            ("m/data.txt", "v2-data"),
                            ("m/note.txt", "v2-note"),
                        ],
                    );
                } else {
                    stage.bundle(
                        "source",
                        &[
                            ("m.asi", "code"),
                            ("m/data.txt", "v1-data"),
                            ("m/note.txt", "v1-note"),
                        ],
                    );
                    stage.start().unwrap();
                    write(&stage.mods().join("m/settings.ini"), "game");
                    write(&stage.mods().join("m/data.txt"), "changed");
                    match action {
                        "update" => {
                            let package = stage.package("source");
                            write(&package.join("m/note.txt"), "v2-note");
                        }
                        "off" => stage.turn("source", false),
                        _ => write(&stage.mods().join("evil.asi"), "evil"),
                    }
                }
            }
            interrupted(&root, action, point);
            let mods = root.join("data").join("game").join("mods-windows");
            assert_eq!(
                fs::read(mods.join("m").join("data.txt")).unwrap(),
                b"changed",
                "{action} {point}"
            );
            assert_eq!(
                fs::read(mods.join("m").join("settings.ini")).unwrap(),
                b"game",
                "{action} {point}"
            );
            let stage = Stage::open(&root);
            stage.start().unwrap();
            if action == "off" {
                let mut want = BTreeMap::new();
                want.insert("m/data.txt".to_owned(), b"changed".to_vec());
                want.insert("m/settings.ini".to_owned(), b"game".to_vec());
                assert_eq!(stage.files(), want, "{action} {point}");
            } else {
                let note = if action == "update" || action == "respell" {
                    b"v2-note"
                } else {
                    b"v1-note"
                };
                assert_right(&stage, note);
                if action == "stray" {
                    assert_eq!(
                        fs::read(stage.aside().join("evil.asi")).unwrap(),
                        b"evil",
                        "{point}"
                    );
                    assert!(!stage.files().contains_key("evil.asi"), "{point}");
                }
            }
        }
    }
}

/// Two mods in turn keep their own settings through a kill at each step of both changes.
#[test]
fn two_mods_in_turn_keep_their_own_settings_through_a_kill() {
    for point in ["game_prepared", "game_marked", "game_written", "game_done"] {
        let dir = TempDir::with_prefix("mods-game-").unwrap();
        let root = without_verbatim(dir.path().canonicalize().unwrap());
        {
            let stage = Stage::open(&root);
            stage.bundle("one", &[("one.asi", "1"), ("config.ini", "one default")]);
            stage.start().unwrap();
            write(&stage.mods().join("config.ini"), "one set");
            stage.turn("one", false);
            stage.bundle("two", &[("two.asi", "2"), ("config.ini", "two default")]);
        }
        interrupted(&root, "there", point);
        {
            let stage = Stage::open(&root);
            stage.start().unwrap();
            assert_eq!(
                fs::read(stage.mods().join("config.ini")).unwrap(),
                b"two default",
                "{point}"
            );
            write(&stage.mods().join("config.ini"), "two set");
            stage.turn("two", false);
            stage.turn("one", true);
        }
        interrupted(&root, "back", point);
        let stage = Stage::open(&root);
        stage.start().unwrap();
        assert_eq!(
            fs::read(stage.mods().join("config.ini")).unwrap(),
            b"one set",
            "{point}"
        );
        stage.turn("one", false);
        stage.turn("two", true);
        stage.start().unwrap();
        assert_eq!(
            fs::read(stage.mods().join("config.ini")).unwrap(),
            b"two set",
            "{point}"
        );
    }
}

/// A kill while a next version gets its copies leaves it with all of them, and the old version
/// with its own.
#[test]
fn a_kill_while_a_next_version_gets_its_copies_loses_no_setting() {
    for point in ["game_prepared", "game_marked", "game_written"] {
        let dir = TempDir::with_prefix("mods-game-").unwrap();
        let root = without_verbatim(dir.path().canonicalize().unwrap());
        {
            let stage = Stage::open(&root);
            for (name, text) in [("kit-1.0", "v1"), ("kit-1.1", "v2")] {
                stage.bundle(name, &[("kit.asi", text), ("a.ini", text), ("b.ini", text)]);
            }
            stage.start().unwrap();
            write(&stage.mods().join("a.ini"), "a set");
            write(&stage.mods().join("b.ini"), "b set");
            stage.turn("kit-1.0", false);
            stage.turn("kit-1.1", true);
        }
        interrupted(&root, "copy", point);
        let stage = Stage::open(&root);
        stage.start().unwrap();
        let read =
            || ["a.ini", "b.ini"].map(|name| fs::read_to_string(stage.mods().join(name)).unwrap());
        assert_eq!(read(), ["a set", "b set"], "{point}");
        write(&stage.mods().join("a.ini"), "a new");
        stage.turn("kit-1.1", false);
        stage.turn("kit-1.0", true);
        stage.start().unwrap();
        assert_eq!(read(), ["a set", "b set"], "{point}");
    }
}

/// The disk is full while a next version gets its copies, and the old version is played once more
/// before the next one is tried again.
#[test]
fn a_next_version_whose_first_start_was_cut_still_gets_every_setting() {
    let stage = Stage::new();
    for (name, text) in [("kit-1.0", "v1"), ("kit-1.1", "v2")] {
        stage.bundle(name, &[("aa.asi", text), ("a.ini", text), ("b.ini", text)]);
    }
    stage.start().unwrap();
    write(&stage.mods().join("a.ini"), "a set");
    write(&stage.mods().join("b.ini"), "b set");
    stage.turn("kit-1.0", false);
    stage.turn("kit-1.1", true);
    super::game::fault::fail_at("game_done");
    let cut = stage.start().is_err();
    assert!(cut);
    stage.turn("kit-1.1", false);
    stage.turn("kit-1.0", true);
    stage.start().unwrap();
    write(&stage.mods().join("a.ini"), "a last");
    stage.turn("kit-1.0", false);
    stage.turn("kit-1.1", true);
    stage.start().unwrap();
    assert_eq!(
        ["a.ini", "b.ini"].map(|name| fs::read_to_string(stage.mods().join(name)).unwrap()),
        ["a last", "b set"]
    );
}

/// A full disk at each step refuses the start and the next start finishes.
#[test]
fn a_full_disk_at_each_step_refuses_the_start_and_the_next_start_finishes() {
    for point in ["game_prepared", "game_marked", "game_written", "game_done"] {
        let stage = Stage::new();
        stage.bundle(
            "source",
            &[
                ("m.asi", "code"),
                ("m/data.txt", "v1-data"),
                ("m/note.txt", "v1-note"),
            ],
        );
        stage.start().unwrap();
        write(&stage.mods().join("m/settings.ini"), "game");
        write(&stage.mods().join("m/data.txt"), "changed");
        let package = stage.package("source");
        write(&package.join("m/note.txt"), "v2-note");
        super::game::fault::fail_at(point);
        let refused = stage.start().unwrap_err();
        assert!(matches!(refused, Error::Space(_)), "{point}: {refused:?}");
        assert_eq!(
            fs::read(stage.mods().join("m/data.txt")).unwrap(),
            b"changed",
            "{point}"
        );
        assert_eq!(
            fs::read(stage.mods().join("m/settings.ini")).unwrap(),
            b"game",
            "{point}"
        );
        stage.start().unwrap();
        assert_right(&stage, b"v2-note");
    }
}

/// A damaged or gone game record keeps the game's changed settings and still removes the files
/// of a mod that is off.
#[test]
fn a_damaged_game_record_keeps_changed_files_and_removes_files_of_mods_that_are_off() {
    for form in 0..5_usize {
        let stage = Stage::new();
        stage.bundle(
            "m",
            &[
                ("m.asi", "code"),
                ("m/data.txt", "v1"),
                ("m/note.txt", "note"),
            ],
        );
        stage.start().unwrap();
        write(&stage.mods().join("m/data.txt"), "changed");
        write(&stage.mods().join("m/settings.ini"), "game");
        let record = stage.record();
        let good = fs::read(&record).unwrap();
        damage(&record, form, &good);
        stage.start().unwrap();
        let mut want = BTreeMap::new();
        want.insert("m.asi".to_owned(), b"code".to_vec());
        want.insert("m/data.txt".to_owned(), b"changed".to_vec());
        want.insert("m/note.txt".to_owned(), b"note".to_vec());
        want.insert("m/settings.ini".to_owned(), b"game".to_vec());
        assert_eq!(stage.files(), want, "{form}");
        stage.turn("m", false);
        let good = fs::read(&record).unwrap_or_default();
        damage(&record, form, &good);
        stage.start().unwrap();
        let mut want = BTreeMap::new();
        want.insert("m/data.txt".to_owned(), b"changed".to_vec());
        want.insert("m/settings.ini".to_owned(), b"game".to_vec());
        assert_eq!(stage.files(), want, "{form}");
        stage.turn("m", true);
        stage.start().unwrap();
        let mut want = BTreeMap::new();
        want.insert("m.asi".to_owned(), b"code".to_vec());
        want.insert("m/data.txt".to_owned(), b"changed".to_vec());
        want.insert("m/note.txt".to_owned(), b"note".to_vec());
        want.insert("m/settings.ini".to_owned(), b"game".to_vec());
        assert_eq!(stage.files(), want, "{form}");
    }
}

/// A junction in the game folder that leads to a folder with a file is never entered, and is
/// left alone over starts with mods on, off and updated; one where SixStar writes goes aside.
#[test]
fn a_junction_in_the_game_folder_is_left_alone_and_never_entered() {
    let stage = Stage::new();
    let away = stage.root.join("away");
    write(&away.join("own.txt"), "made by the game");
    stage.bundle("m", &[("m.asi", "code-v1"), ("m/data.txt", "v1")]);
    stage.start().unwrap();
    let link = stage.mods().join("sub");
    junction::create(&away, &link).unwrap();

    stage.start().unwrap();
    assert_eq!(fs::read(away.join("own.txt")).unwrap(), b"made by the game");
    assert!(!stage.files().contains_key("sub/own.txt"));
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );

    write(&stage.mods().join("m/settings.ini"), "saved");
    stage.turn("m", false);
    stage.start().unwrap();
    assert_eq!(fs::read(away.join("own.txt")).unwrap(), b"made by the game");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        stage.files().keys().cloned().collect::<Vec<_>>(),
        ["m/settings.ini".to_owned()]
    );

    let package = stage.package("m");
    write(&package.join("m.asi"), "code-v2");
    write(&package.join("m/data.txt"), "v2");
    stage.turn("m", true);
    stage.start().unwrap();
    assert_eq!(fs::read(away.join("own.txt")).unwrap(), b"made by the game");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let tree = stage.files();
    assert_eq!(
        tree.get("m.asi").map(Vec::as_slice),
        Some(b"code-v2".as_slice())
    );
    assert_eq!(
        tree.get("m/data.txt").map(Vec::as_slice),
        Some(b"v2".as_slice())
    );
    assert_eq!(
        tree.get("m/settings.ini").map(Vec::as_slice),
        Some(b"saved".as_slice())
    );

    let evil = stage.mods().join("evil.asi");
    junction::create(&away, &evil).unwrap();
    stage.start().unwrap();
    let gone = fs::symlink_metadata(&evil).unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);
    assert!(
        fs::symlink_metadata(stage.aside().join("evil.asi"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(away.join("own.txt")).unwrap(), b"made by the game");

    junction::create(&away, stage.mods().join("w")).unwrap();
    stage.bundle("w", &[("w.asi", "w-code"), ("w/data.txt", "w-data")]);
    stage.start().unwrap();
    assert!(
        fs::symlink_metadata(stage.aside().join("w"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        fs::symlink_metadata(stage.mods().join("w"))
            .unwrap()
            .is_dir()
    );
    assert_eq!(
        fs::read(stage.mods().join("w/data.txt")).unwrap(),
        b"w-data"
    );
    assert_eq!(fs::read(away.join("own.txt")).unwrap(), b"made by the game");

    let stage = Stage::new();
    let away = stage.root.join("away2");
    write(&away.join("own.txt"), "kept");
    stage.bundle("m", &[("m.asi", "code")]);
    fs::create_dir_all(stage.game()).unwrap();
    junction::create(&away, stage.mods()).unwrap();
    stage.start().unwrap();
    assert_eq!(fs::read(away.join("own.txt")).unwrap(), b"kept");
    assert!(
        fs::symlink_metadata(stage.aside().join("mods-windows"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(stage.mods().join("m.asi")).unwrap(), b"code");
}

/// What the game puts where SixStar wants to write is kept and never loaded.
#[test]
fn what_lies_where_sixstar_wants_to_write_is_kept_and_not_loaded() {
    let made = b"made by the game";
    for case in [
        "file at code",
        "folder at code",
        "folder at data",
        "file at folder",
        "junction at folder",
        "junction at data",
        "junction at mods",
        "code in other letters",
        "file at mods",
    ] {
        let stage = Stage::new();
        let away = stage.root.join("away");
        write(&away.join("own.txt"), "made by the game");
        stage.bundle(
            "source",
            &[
                ("m.asi", "code"),
                ("m/data.txt", "v1-data"),
                ("m/note.txt", "v1-note"),
            ],
        );
        stage.start().unwrap();
        let mods = stage.mods();
        let folder = |at: &Path| {
            fs::create_dir_all(at).unwrap();
            write(&at.join("own.txt"), "made by the game");
        };
        match case {
            "file at code" => {
                fs::remove_file(mods.join("m.asi")).unwrap();
                write(&mods.join("m.asi"), "made by the game");
            }
            "folder at code" => {
                fs::remove_file(mods.join("m.asi")).unwrap();
                folder(&mods.join("m.asi"));
            }
            "folder at data" => {
                fs::remove_file(mods.join("m/data.txt")).unwrap();
                folder(&mods.join("m/data.txt"));
            }
            "file at folder" => {
                fs::remove_dir_all(mods.join("m")).unwrap();
                write(&mods.join("m"), "made by the game");
            }
            "junction at folder" => {
                fs::remove_dir_all(mods.join("m")).unwrap();
                junction::create(&away, mods.join("m")).unwrap();
            }
            "junction at data" => {
                fs::remove_file(mods.join("m/data.txt")).unwrap();
                junction::create(&away, mods.join("m/data.txt")).unwrap();
            }
            "junction at mods" => {
                fs::remove_dir_all(&mods).unwrap();
                junction::create(&away, &mods).unwrap();
            }
            "file at mods" => {
                fs::remove_dir_all(&mods).unwrap();
                write(&mods, "made by the game");
            }
            _ => write(&mods.join("m.asi"), "made by the game"),
        }
        for _ in 0..2 {
            let result = stage.start();
            if result.is_ok() {
                assert_eq!(fs::read(mods.join("m.asi")).unwrap(), b"code", "{case}");
                assert_eq!(
                    fs::read(mods.join("m/data.txt")).unwrap(),
                    b"v1-data",
                    "{case}"
                );
                assert_eq!(
                    fs::read(mods.join("m/note.txt")).unwrap(),
                    b"v1-note",
                    "{case}"
                );
                assert!(stage.files().contains_key("m.asi"), "{case}");
            }
            assert_eq!(fs::read(away.join("own.txt")).unwrap(), made, "{case}");
        }
        assert!(holds(&stage.game(), made), "{case}: gone");
    }
}

/// Two builds in turn: each loads its own and the person's mods, and the settings are the same.
#[test]
fn two_builds_in_turn_each_load_their_own_mods_and_keep_the_settings() {
    let stage = Stage::new();
    stage.bundle(
        "kit",
        &[
            ("m.asi", "code"),
            ("m/data.txt", "v1"),
            ("m/note.txt", "note"),
        ],
    );
    stage.start().unwrap();
    write(&stage.mods().join("m/settings.ini"), "saved");
    write(&stage.mods().join("m/data.txt"), "changed");

    let other = stage.root.join("other");
    write(&other.join("bin").join("larp.exe"), "larp");
    write(&other.join("mods").join("build.asi"), "build");
    let tools = Tools::find(stage.data.path()).unwrap();
    let any_on = active(&tools).unwrap();
    let exe = Path::new("bin").join("larp.exe");
    super::game::sync(&tools, &other, &exe, any_on).unwrap();
    let mut want = BTreeMap::new();
    want.insert("build.asi".to_owned(), b"build".to_vec());
    want.insert("m.asi".to_owned(), b"code".to_vec());
    want.insert("m/data.txt".to_owned(), b"changed".to_vec());
    want.insert("m/note.txt".to_owned(), b"note".to_vec());
    want.insert("m/settings.ini".to_owned(), b"saved".to_vec());
    assert_eq!(stage.files(), want);

    stage.start().unwrap();
    let mut want = BTreeMap::new();
    want.insert("m.asi".to_owned(), b"code".to_vec());
    want.insert("m/data.txt".to_owned(), b"changed".to_vec());
    want.insert("m/note.txt".to_owned(), b"note".to_vec());
    want.insert("m/settings.ini".to_owned(), b"saved".to_vec());
    assert_eq!(stage.files(), want);
}

/// A folder the old version left, emptied of SixStar's files, makes room for a new file.
#[test]
fn a_new_version_with_a_file_in_the_place_of_an_old_folder_starts() {
    let stage = Stage::new();
    stage.bundle("v1", &[("m.asi", "1"), ("conf/sub/x.ini", "x")]);
    stage.start().unwrap();
    stage.drop_mod("v1");
    stage.bundle("v2", &[("m.asi", "2"), ("conf", "x")]);
    stage.start().unwrap();
    let mut want = BTreeMap::new();
    want.insert("m.asi".to_owned(), b"2".to_vec());
    want.insert("conf".to_owned(), b"x".to_vec());
    assert_eq!(stage.files(), want);
}

/// A data folder whose path is `data_len` characters long.
fn long_root(base: &Path, data_len: usize) -> PathBuf {
    // The data folder is `<root>\data`.
    let mut root = base.to_owned();
    let mut need = data_len - "\\data".len() - root.as_os_str().len();
    while need > 0 {
        let take = (need - 1).min(40);
        root.push("d".repeat(take));
        need -= take + 1;
        if need == 1 {
            break;
        }
    }
    root
}

/// Sets Windows' long-path setting to `value` in the registry; false where that cannot be done.
fn set_long_paths(value: u32) -> bool {
    Command::new("reg")
        .args(["add", r"HKLM\SYSTEM\CurrentControlSet\Control\FileSystem"])
        .args(["/v", "LongPathsEnabled", "/t", "REG_DWORD", "/d"])
        .arg(value.to_string())
        .arg("/f")
        .status()
        .is_ok_and(|status| status.success())
}

/// Windows' long-path setting as the registry holds it; `None` where it cannot be read.
fn long_paths_enabled() -> Option<u32> {
    let output = Command::new("reg")
        .args(["query", r"HKLM\SYSTEM\CurrentControlSet\Control\FileSystem"])
        .args(["/v", "LongPathsEnabled"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let word = text
        .lines()
        .find(|line| line.contains("LongPathsEnabled"))?
        .split_whitespace()
        .last()?;
    u32::from_str_radix(word.trim_start_matches("0x"), 16).ok()
}

/// The two checksums in a waiting file's place take a long data folder past 260 units, which std's
/// rename gets along with where Windows opens no longer path, as delivered. A runner with long
/// paths on hides that, so the setting is turned off for a child process and put back after it.
#[test]
fn a_changed_setting_waits_below_a_longer_data_folder() {
    let prior = long_paths_enabled();
    if prior == Some(1) && !set_long_paths(0) {
        return;
    }
    let child = Command::new(env::current_exe().unwrap())
        .args([
            "engine::mods::tests::long_paths_child",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .status();
    if prior == Some(1) {
        assert!(set_long_paths(1), "the long-path setting goes back");
    }
    assert!(
        child.unwrap().success(),
        "long paths off: the waiting setting still moves"
    );
}

#[test]
#[ignore = "started by the long path test with Windows' long paths off"]
fn long_paths_child() {
    let folder = TempDir::with_prefix("long-data-").unwrap();
    let base = without_verbatim(folder.path().canonicalize().unwrap());
    for len in [100, 130] {
        let stage = Stage::with_folder(&long_root(&base, len), None);
        stage.bundle("kit-1.0", &[("kit.asi", "1"), ("config.ini", "v1")]);
        stage.start().unwrap();
        write(&stage.mods().join("config.ini"), "set");
        stage.turn("kit-1.0", false);
        stage.bundle("kit-1.1", &[("kit.asi", "2"), ("config.ini", "v2")]);
        stage
            .start()
            .unwrap_or_else(|error| panic!("{len} units: {error:?}"));
        assert!(
            all_bytes(&stage.kept()).iter().any(|bytes| bytes == b"set"),
            "{len} units: the changed setting waits"
        );
        stage
            .start()
            .unwrap_or_else(|error| panic!("{len} units, again: {error:?}"));
    }
}

/// A record another program holds for a moment is waited for, and one held past the wait is
/// refused by its path: two mods never come to share one setting.
/// Takes the two waits: the record is held for longer than the store waits once.
#[test]
fn a_record_held_for_a_moment_keeps_each_mods_setting() {
    let stage = Stage::new();
    stage.bundle("one", &[("one.asi", "1"), ("config.ini", "one default")]);
    stage.start().unwrap();
    write(&stage.mods().join("config.ini"), "one set");
    let record = stage.record();
    let held = hold(&record, 0);
    let release = thread::spawn(move || {
        thread::sleep(HALF);
        drop(held);
    });
    stage.start().unwrap();
    release.join().unwrap();
    let good = fs::read(&record).unwrap();
    let held = hold(&record, 0);
    let refused = stage.start();
    drop(held);
    assert!(
        matches!(&refused, Err(Error::InUse(at)) if *at == record),
        "{refused:?}"
    );
    assert_eq!(fs::read(&record).unwrap(), good);
    stage.turn("one", false);
    stage.bundle("two", &[("two.asi", "2"), ("config.ini", "two default")]);
    stage.start().unwrap();
    assert_eq!(
        fs::read(stage.mods().join("config.ini")).unwrap(),
        b"two default"
    );
    write(&stage.mods().join("config.ini"), "two set");
    stage.turn("two", false);
    stage.turn("one", true);
    stage.start().unwrap();
    assert_eq!(
        fs::read(stage.mods().join("config.ini")).unwrap(),
        b"one set"
    );
}

/// A setting marked read-only is the person's: an update leaves it, and another mod's file waits
/// for its own mod.
#[test]
fn a_setting_marked_read_only_is_kept_by_an_update_and_waits_for_another_mod() {
    let stage = Stage::new();
    stage.bundle("one", &[("one.asi", "1"), ("config.ini", "one default")]);
    stage.start().unwrap();
    let config = stage.mods().join("config.ini");
    let mut rights = fs::metadata(&config).unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(&config, rights).unwrap();
    write(&stage.package("one").join("config.ini"), "newer");
    stage.start().unwrap();
    assert_eq!(fs::read(&config).unwrap(), b"one default");
    stage.turn("one", false);
    stage.bundle("two", &[("two.asi", "2"), ("config.ini", "two default")]);
    stage.start().unwrap();
    assert_eq!(fs::read(&config).unwrap(), b"two default");
}

/// A listed mod whose waiting file has the name of a folder a later version needs: the changed
/// setting is set aside and the start goes on.
#[test]
fn a_waiting_file_in_the_way_of_a_folder_sets_the_changed_file_aside() {
    let stage = Stage::new();
    let zip = |entries: &[(&str, &str)]| {
        use std::io::Write as _;
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in entries {
            archive
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(text.as_bytes()).unwrap();
        }
        archive.finish().unwrap().into_inner()
    };
    let install = |id: &str, entries: &[(&str, &str)]| {
        let archive = zip(entries);
        let hash: [u8; 32] = digest::digest(&digest::SHA256, &archive)
            .as_ref()
            .try_into()
            .unwrap();
        let server = Server::of(&archive);
        let entry = Mod {
            id: id.to_owned(),
            name: id.to_owned(),
            line: String::new(),
            licence: "MIT".to_owned(),
            credits: "Sample".to_owned(),
            group: None,
            maker: None,
            tested: false,
            needs: Vec::new(),
            files: vec![ModFile {
                file: list::File {
                    addresses: vec![server.address("release")],
                    kind: Kind::Zip,
                    size: archive.len() as u64,
                    sha256: hash,
                },
                installed: entries.iter().map(|(name, _)| (*name).to_owned()).collect(),
                within: None,
            }],
        };
        install_with(
            &Conduct::through(server.door),
            &stage.data,
            &entry,
            &[],
            &Cancel::default(),
            &mut |_| {},
        )
        .unwrap();
    };
    install("alpha", &[("alpha.asi", "code"), ("m", "old")]);
    stage.start().unwrap();
    write(&stage.mods().join("m"), "changed v1");
    stage.turn("alpha", false);
    install("beta", &[("beta.asi", "code"), ("m", "beta")]);
    stage.start().unwrap();
    stage.turn("beta", false);
    install("alpha", &[("alpha.asi", "code"), ("m/data.txt", "v2data")]);
    stage.turn("alpha", true);
    stage.start().unwrap();
    write(&stage.mods().join("m/data.txt"), "changed v2");
    stage.turn("alpha", false);
    install("gamma", &[("gamma.asi", "code"), ("m/data.txt", "gamma")]);
    stage.start().unwrap();
    assert_eq!(fs::read(stage.mods().join("m/data.txt")).unwrap(), b"gamma");
    assert!(
        all_bytes(&stage.aside())
            .iter()
            .any(|bytes| bytes == b"changed v2"),
        "the changed setting is set aside"
    );
    assert!(
        all_bytes(&stage.kept())
            .iter()
            .any(|bytes| bytes == b"changed v1"),
        "the first waiting setting stays"
    );
}

/// An update goes through while another program holds a file of the replaced package: that
/// package keeps its folder for good, its list gone.
/// Takes the wait: the held file is held for longer than the store waits.
#[test]
fn an_update_goes_through_while_a_file_of_the_replaced_package_is_held() {
    let stage = Stage::new();
    let bytes = b"shared";
    let hash: [u8; 32] = digest::digest(&digest::SHA256, bytes)
        .as_ref()
        .try_into()
        .unwrap();
    let server = Server::of(bytes);
    let address = server.address("release");
    let install = |files: &[&str]| {
        let entry = Mod {
            id: "alpha".to_owned(),
            name: "Alpha".to_owned(),
            line: String::new(),
            licence: "MIT".to_owned(),
            credits: "Sample".to_owned(),
            group: None,
            maker: None,
            tested: false,
            needs: Vec::new(),
            files: files
                .iter()
                .map(|installed| ModFile {
                    file: list::File {
                        addresses: vec![address.clone()],
                        kind: Kind::Plain,
                        size: bytes.len() as u64,
                        sha256: hash,
                    },
                    installed: vec![(*installed).to_owned()],
                    within: None,
                })
                .collect(),
        };
        install_with(
            &Conduct::through(server.door),
            &stage.data,
            &entry,
            &[],
            &Cancel::default(),
            &mut |_| {},
        )
        .unwrap()
    };
    let first = install(&["alpha.asi", "alpha.ini"]);
    let old = first.installed()[0].folder(&stage.data);
    let held = hold(&old.join("alpha.ini"), 0);
    let second = install(&["alpha.asi", "alpha.txt"]);
    drop(held);
    assert!(
        second.installed()[0]
            .folder(&stage.data)
            .join("alpha.txt")
            .is_file()
    );
    assert!(
        old.join("alpha.asi").is_file(),
        "the replaced package stays"
    );
    assert!(!old.with_extension("json").exists(), "its list went");
    set_enabled(&stage.data, &second.installed()[0], false).unwrap();
    assert!(old.join("alpha.asi").is_file(), "and stays after a change");
}
