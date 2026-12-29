//! What only Windows does to the store: files that other programs hold, junctions, its records in
//! one file and the lists beside its packages. The rules both systems share are tested with the
//! downloads.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use tempfile::TempDir;

use super::*;
use crate::engine::state::{Folders, State, without_verbatim};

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
