use super::{Fixture, SetupError, fs, prepare_build, snapshot, symlink};
use crate::engine::builds::Installed;
use crate::engine::fetch::Cancel;
use crate::engine::mods::publish::fault::{self, Point};
use crate::engine::mods::{self, Store};
use crate::engine::state::{DataFolder, Folders, State};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use rustix::fs::RenameFlags;
use rustix::io::Errno;

#[test]
fn losing_the_lock_after_the_plan_prevents_a_loading_view_change() {
    let fixture = Fixture::new("lost-mod-lock");
    let files = fixture.files();
    let first = fixture.prepare(&files, &mut Vec::new()).unwrap();
    let mut state = State::open(Folders {
        config: fixture.host().config,
        data: fixture.data.clone(),
    })
    .unwrap();
    state.settings_mut().game_folder = Some(fixture.scratch.0.join("original"));
    state.settings_mut().game_exe = Some(fixture.scratch.0.join("original/test.exe"));
    let data = state.judge().unwrap();
    let source = fixture.scratch.0.join("beacon.asi");
    fs::write(&source, b"inert").unwrap();
    mods::inspect(&source)
        .unwrap()
        .import(&data, &Cancel::default())
        .unwrap();
    let lock = fixture.data.join("game.lock");
    let before = snapshot(&fixture.data.join("tools/.setup"));
    let mut held = None;
    let result = super::prepare_with(
        &fixture.conduct(),
        &fixture.tools(),
        &files,
        &fixture.host(),
        &Cancel::default(),
        &mut |event| {
            if matches!(event, super::Event::Plan(_)) {
                fs::rename(&lock, fixture.scratch.0.join("previous-lock")).unwrap();
                let file = fs::File::create_new(&lock).unwrap();
                file.try_lock().unwrap();
                held = Some(file);
            }
        },
    );
    assert!(held.is_some());
    assert!(matches!(
        result,
        Err(super::SetupError::Mods(mods::Error::GameState(_)))
    ));
    assert_eq!(snapshot(&fixture.data.join("tools/.setup")), before);
    drop(held);
    let again = fixture.prepare(&files, &mut Vec::new()).unwrap();
    assert_eq!(again.larp_exe, first.larp_exe);
    assert_eq!(
        fs::read(again.larp_exe.with_file_name("mods/beacon.asi")).unwrap(),
        b"inert"
    );
}

/// Asked from beside a Play whose setup ends, here with an error: the released program takes no
/// address without HTTPS.
#[test]
fn a_setup_is_shown_as_one_until_its_play_is_over() {
    use crate::engine::launch::{Holder, holder};

    let fixture = Fixture::new("shown-setup");
    let files = fixture.files();
    let mut state = State::open(Folders {
        config: fixture.host().config,
        data: fixture.data.clone(),
    })
    .unwrap();
    state.settings_mut().game_folder = Some(fixture.scratch.0.join("original"));
    state.settings_mut().game_exe = Some(fixture.scratch.0.join("original/test.exe"));
    let data = state.judge().unwrap();
    let asked = || holder(&fixture.data).unwrap();
    assert_eq!(asked(), None);
    let mut seen = Vec::new();
    super::prepare(
        &data,
        &files,
        &fixture.host(),
        &Cancel::default(),
        &mut |_| seen.push(asked()),
    )
    .unwrap_err();
    assert!(!seen.is_empty(), "the setup got as far as its plan");
    let setup = Some(Holder::Setup);
    assert!(seen.iter().all(|now| *now == setup), "{seen:?}");
    assert_eq!(asked(), setup, "between the setup and the game");
    drop(data);
    let start = std::time::Instant::now();
    while asked().is_some() {
        assert!(start.elapsed().as_secs() < 20, "still {:?}", asked());
    }
}

/// At the first report nothing was written yet; at the second one a download already was.
#[test]
fn a_tools_folder_that_changes_during_a_setup_gets_no_write_and_no_start() {
    for (at, replaced, chained) in [
        (0, false, false),
        (0, true, false),
        (1, false, false),
        (1, true, false),
        (0, false, true),
        (1, false, true),
        (1, true, true),
    ] {
        let fixture = Fixture::new("moved-tools");
        let root = &fixture.scratch.0;
        let [first, second, aside] = ["first", "second", "aside"].map(|name| root.join(name));
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(second.join(".mods")).unwrap();
        fs::write(second.join(".mods/keep"), b"unrelated").unwrap();
        let link = fixture.data.join("tools");
        let hop = root.join("hop");
        if chained {
            symlink(&hop, &link).unwrap();
            symlink(&first, &hop).unwrap();
        } else {
            symlink(&first, &link).unwrap();
        }
        let mut files = fixture.files();
        let ready = fixture.prepare(&files, &mut Vec::new()).unwrap();
        assert!(ready.larp_exe.starts_with(&first));
        assert_eq!(ready.read_only, [first.as_path()]);
        assert_eq!(ready.tools, fixture.tools());
        files.larp = fixture.larp("v2");
        let untouched = snapshot(&second);
        let prepared = snapshot(&first.join(".setup"));
        let mut reports = 0;
        let result = super::prepare_with(
            &fixture.conduct(),
            &fixture.tools(),
            &files,
            &fixture.host(),
            &Cancel::default(),
            &mut |event| {
                let reached = match at {
                    0 => matches!(event, super::Event::Plan(_)),
                    _ => matches!(
                        event,
                        super::Event::Done {
                            part: super::Part::Proton
                        }
                    ),
                };
                if reached {
                    reports += 1;
                    if replaced {
                        fs::rename(&first, &aside).unwrap();
                        fs::rename(&second, &first).unwrap();
                    } else if chained {
                        fs::remove_file(&hop).unwrap();
                        symlink(&second, &hop).unwrap();
                    } else {
                        fs::remove_file(&link).unwrap();
                        symlink(&second, &link).unwrap();
                    }
                }
            },
        );
        assert_eq!(reports, 1);
        assert!(
            matches!(
                result,
                Err(super::SetupError::Mods(mods::Error::MovedTools))
            ),
            "{result:?}"
        );
        let (checked, other) = if replaced {
            (&aside, &first)
        } else {
            (&first, &second)
        };
        assert_eq!(snapshot(other), untouched);
        assert_eq!(snapshot(&checked.join(".setup")), prepared);
    }
}

#[test]
fn reused_official_layout_is_stable_for_each_enablement() {
    let fixture = Fixture::new("active-mods");
    let source = fixture.scratch.0.join("beam.dll");
    fs::write(&source, b"inert").unwrap();
    let mut state = State::open(Folders {
        config: fixture.host().config,
        data: fixture.data.clone(),
    })
    .unwrap();
    state.settings_mut().game_folder = Some(fixture.scratch.0.join("original"));
    state.settings_mut().game_exe = Some(fixture.scratch.0.join("original/test.exe"));
    let data = state.judge().unwrap();
    let files = fixture.files();
    let first = fixture.prepare(&files, &mut Vec::new()).unwrap();
    let mut store = mods::inspect(&source)
        .unwrap()
        .import(&data, &Cancel::default())
        .unwrap();
    for on in [true, false, true] {
        if store.installed()[0].enabled() != on {
            store = mods::set_enabled(&data, &store.installed()[0], on).unwrap();
        }
        let prepared = fixture.prepare(&files, &mut Vec::new()).unwrap();
        assert_eq!(first.larp_exe, prepared.larp_exe);
        let before = snapshot(&fixture.data.join("tools/.setup"));
        let again = fixture.prepare(&files, &mut Vec::new()).unwrap();
        assert_eq!(again, prepared);
        assert_eq!(snapshot(&fixture.data.join("tools/.setup")), before);
        let view = again.larp_exe.with_file_name("mods");
        assert_eq!(fs::read_dir(&view).unwrap().count(), usize::from(on));
        assert_eq!(
            fs::read(view.join("beam.dll")).ok(),
            on.then(|| b"inert".to_vec())
        );
        assert_eq!(fs::read(&source).unwrap(), b"inert");
    }
}

fn claim(root: &Path) -> DataFolder {
    fs::create_dir_all(root.join("original")).unwrap();
    fs::write(root.join("original/start.exe"), b"MZ").unwrap();
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("data"),
    })
    .unwrap();
    state.settings_mut().game_folder = Some(root.join("original"));
    state.settings_mut().game_exe = Some(root.join("original/start.exe"));
    state.judge().unwrap()
}

fn plane(root: &Path) -> Installed {
    let release = root.join("data/tools/plane");
    fs::create_dir_all(release.join("bin")).unwrap();
    fs::write(release.join("bin/larp.exe"), b"larp").unwrap();
    fs::write(root.join("data/tools/SDL3.dll"), b"sdl").unwrap();
    Installed {
        source: [1; 32].into(),
        sha256: [0; 32].into(),
        id: "plane".into(),
        version: "v1".into(),
        root: release,
        executable: "bin/larp.exe".into(),
        published: 1,
        fraction: String::new(),
        damaged: false,
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: crate::engine::list::Engine::Larp,
    }
}

fn add_bundle(root: &Path, data: &DataFolder) {
    let source = root.join("source");
    fs::create_dir_all(source.join("m")).unwrap();
    fs::write(source.join("m.asi"), b"code").unwrap();
    fs::write(source.join("m/data.txt"), b"v1-data").unwrap();
    fs::write(source.join("m/note.txt"), b"v1-note").unwrap();
    mods::inspect(&source)
        .unwrap()
        .import(data, &Cancel::default())
        .unwrap();
}

fn start(data: &DataFolder, build: &Installed) -> Result<PathBuf, SetupError> {
    prepare_build(data, build, &data.path().join("tools"))
}

fn game_tree(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    tree(&root.join("data/game/mods"))
}

/// Every file below a folder, by its path in it.
fn tree(folder: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    fn visit(folder: &Path, prefix: &str, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        for entry in entries {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let key = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let path = entry.path();
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                visit(&path, &key, out);
            } else {
                out.insert(key, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    visit(folder, "", &mut out);
    out
}

fn writes_game_files(data: &DataFolder, update: bool) {
    let mods = data.path().join("game/mods");
    fs::write(mods.join("m/settings.ini"), b"game").unwrap();
    fs::write(mods.join("m/data.txt"), b"changed").unwrap();
    if update {
        let store = Store::read(data.path()).unwrap();
        let package = store.installed()[0].folder(data);
        fs::write(package.join("m/note.txt"), b"v2-note").unwrap();
    }
}

fn assert_right(root: &Path, note: &[u8]) {
    let tree = game_tree(root);
    assert_eq!(
        tree.get("m/settings.ini").map(Vec::as_slice),
        Some(b"game".as_slice())
    );
    assert_eq!(
        tree.get("m/data.txt").map(Vec::as_slice),
        Some(b"changed".as_slice())
    );
    assert_eq!(tree.get("m/note.txt").map(Vec::as_slice), Some(note));
    assert_eq!(
        tree.get("m.asi").map(Vec::as_slice),
        Some(b"code".as_slice())
    );
    assert!(
        fs::symlink_metadata(root.join("data/game/mods/m.asi"))
            .unwrap()
            .is_symlink()
    );
    assert!(!root.join("data/game/.sixstar-mods-writing").exists());
    assert!(!root.join("data/tools/.mods/.game-mods-writing").exists());
}

fn interrupted(root: &Path, action: &str, point: Point) {
    let status = Command::new(env::current_exe().unwrap())
        .args([
            "engine::setup::tests::mods::interrupted_game_sync",
            "--exact",
            "--ignored",
        ])
        .env("GAME_ROOT", root)
        .env("GAME_ACTION", action)
        .env("GAME_POINT", point.name())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73), "{action} at {point:?}");
}

#[test]
#[ignore = "started by the game folder interruption tests"]
fn interrupted_game_sync() {
    let root = PathBuf::from(env::var_os("GAME_ROOT").unwrap());
    let data = claim(&root);
    let build = plane(&root);
    fault::stop_at(env::var("GAME_POINT").unwrap());
    start(&data, &build).unwrap();
    panic!("the game sync point was not reached");
}

#[test]
fn a_kill_at_any_step_of_bringing_game_mods_in_line_leaves_the_next_start_whole() {
    for (action, points) in [
        (
            "update",
            [
                Point::GamePrepared,
                Point::GameMarked,
                Point::GameWritten,
                Point::GameDone,
            ]
            .as_slice(),
        ),
        (
            "link",
            [
                Point::GamePrepared,
                Point::GameMarked,
                Point::GameWritten,
                Point::GameDone,
            ]
            .as_slice(),
        ),
        ("off", [Point::GameWritten, Point::GameDone].as_slice()),
        ("stray", [Point::GameWritten].as_slice()),
    ] {
        for &point in points {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            {
                let data = claim(&root);
                let build = plane(&root);
                add_bundle(&root, &data);
                start(&data, &build).unwrap();
                writes_game_files(&data, action == "update");
                if action == "link" {
                    fs::remove_file(root.join("data/game/mods/m.asi")).unwrap();
                }
                if action == "off" {
                    let store = Store::read(data.path()).unwrap();
                    let off = mods::set_enabled(&data, &store.installed()[0], false).unwrap();
                    assert!(!off.installed()[0].enabled());
                }
                if action == "stray" {
                    fs::write(root.join("data/game/mods/evil.asi"), b"evil").unwrap();
                }
            }
            interrupted(&root, action, point);
            assert_eq!(
                fs::read(root.join("data/game/mods/m/data.txt")).unwrap(),
                b"changed",
                "{action} at {point:?}"
            );
            assert_eq!(
                fs::read(root.join("data/game/mods/m/settings.ini")).unwrap(),
                b"game",
                "{action} at {point:?}"
            );
            let data = claim(&root);
            let build = plane(&root);
            start(&data, &build).unwrap();
            if action == "off" {
                let tree = game_tree(&root);
                assert_eq!(
                    tree.keys().cloned().collect::<Vec<_>>(),
                    ["m/data.txt".to_owned(), "m/settings.ini".to_owned()],
                    "off at {point:?}: {tree:?}"
                );
            } else {
                assert_right(
                    &root,
                    if action == "update" {
                        b"v2-note"
                    } else {
                        b"v1-note"
                    },
                );
                if action == "stray" {
                    assert_eq!(
                        fs::read(root.join("data/game/mods-set-aside/evil.asi")).unwrap(),
                        b"evil"
                    );
                    assert!(!root.join("data/game/mods/evil.asi").exists());
                }
            }
        }
    }
}

#[test]
fn a_full_disk_refuses_the_start_with_its_reason_and_the_next_start_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    {
        let data = claim(&root);
        let build = plane(&root);
        add_bundle(&root, &data);
        start(&data, &build).unwrap();
        writes_game_files(&data, true);
    }
    fault::reset();
    fault::fail_full_at(Point::GamePrepared);
    let failed = {
        let data = claim(&root);
        let build = plane(&root);
        start(&data, &build).unwrap_err()
    };
    assert!(
        matches!(&failed, SetupError::Mods(mods::Error::Space(_))),
        "{failed:?}"
    );
    assert!(failed.to_string().contains("the disk is full"), "{failed}");
    fault::reset();
    let data = claim(&root);
    let build = plane(&root);
    start(&data, &build).unwrap();
    assert_right(&root, b"v2-note");
}

fn bundle(root: &Path, data: &DataFolder, name: &str, files: &[(&str, &[u8])]) {
    let source = root.join(name);
    for (path, bytes) in files {
        let path = source.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    mods::inspect(&source)
        .unwrap()
        .import(data, &Cancel::default())
        .unwrap();
}

fn turn(data: &DataFolder, name: &str, on: bool) {
    let store = Store::read(data.path()).unwrap();
    let item = store
        .installed()
        .iter()
        .find(|item| item.name() == name)
        .unwrap();
    mods::set_enabled(data, item, on).unwrap();
}

fn drop_mod(data: &DataFolder, name: &str) {
    let store = Store::read(data.path()).unwrap();
    let item = store
        .installed()
        .iter()
        .find(|item| item.name() == name)
        .unwrap();
    mods::remove(data, item).unwrap();
}

/// After each kill the record still knows what SixStar put there.
#[test]
fn after_each_kill_the_next_update_and_the_removal_still_reach_the_file() {
    for point in [
        Point::GamePrepared,
        Point::GameMarked,
        Point::GameWritten,
        Point::GameDone,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        {
            let data = claim(&root);
            let build = plane(&root);
            add_bundle(&root, &data);
            start(&data, &build).unwrap();
            writes_game_files(&data, true);
        }
        interrupted(&root, "update", point);
        let data = claim(&root);
        let build = plane(&root);
        start(&data, &build).unwrap();
        assert_right(&root, b"v2-note");
        let package = Store::read(data.path()).unwrap().installed()[0].folder(&data);
        fs::write(package.join("m/note.txt"), b"v3-note").unwrap();
        start(&data, &build).unwrap();
        assert_right(&root, b"v3-note");
        turn(&data, "source", false);
        start(&data, &build).unwrap();
        assert_eq!(
            game_tree(&root).keys().cloned().collect::<Vec<_>>(),
            ["m/data.txt".to_owned(), "m/settings.ini".to_owned()],
            "{point:?}"
        );
    }
}

/// The disk fills up at each step.
#[test]
fn a_full_disk_at_each_step_loses_nothing() {
    for point in [
        Point::GamePrepared,
        Point::GameMarked,
        Point::GameWritten,
        Point::GameDone,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        add_bundle(&root, &data);
        start(&data, &build).unwrap();
        writes_game_files(&data, true);
        fault::reset();
        fault::fail_full_at(point);
        let failed = start(&data, &build).unwrap_err();
        assert!(
            matches!(&failed, SetupError::Mods(mods::Error::Space(_))),
            "{point:?}: {failed:?}"
        );
        fault::reset();
        start(&data, &build).unwrap();
        assert_right(&root, b"v2-note");
    }
}

/// Two mods ship one settings file and are on in turn.
#[test]
fn two_mods_in_turn_keep_their_own_settings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let build = plane(&root);
    let file = root.join("data/game/mods/config.ini");
    bundle(
        &root,
        &data,
        "one",
        &[("one.asi", b"1"), ("config.ini", b"one default")],
    );
    start(&data, &build).unwrap();
    fs::write(&file, b"one set").unwrap();
    turn(&data, "one", false);
    bundle(
        &root,
        &data,
        "two",
        &[("two.asi", b"2"), ("config.ini", b"two default")],
    );
    start(&data, &build).unwrap();
    let two = fs::read_to_string(&file).unwrap();
    fs::write(&file, b"two set").unwrap();
    turn(&data, "two", false);
    turn(&data, "one", true);
    start(&data, &build).unwrap();
    let one = fs::read_to_string(&file).unwrap();
    assert_eq!((two.as_str(), one.as_str()), ("two default", "one set"));
}

/// A newer version spells a changed file or its folder in other letters.
#[test]
fn a_version_in_other_letters_keeps_the_settings() {
    let mut seen = Vec::new();
    for (old, new) in [("m/Data.txt", "m/data.txt"), ("M/data.txt", "m/data.txt")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        bundle(
            &root.join("1"),
            &data,
            "kit",
            &[("m.asi", b"1"), (old, b"v1 default")],
        );
        start(&data, &build).unwrap();
        fs::write(root.join("data/game/mods").join(old), b"set").unwrap();
        drop_mod(&data, "kit");
        bundle(
            &root.join("2"),
            &data,
            "kit",
            &[("m.asi", b"2"), (new, b"v2 default")],
        );
        start(&data, &build).unwrap();
        let mut tree = game_tree(&root);
        tree.remove("m.asi");
        seen.push(
            tree.into_iter()
                .map(|(name, bytes)| (name, String::from_utf8(bytes).unwrap()))
                .collect::<Vec<_>>(),
        );
    }
    let right = vec![("m/data.txt".to_owned(), "set".to_owned())];
    assert_eq!(seen, [right.clone(), right]);
}

/// A kill while a name gets its other letters keeps the changed file, and the next start ends
/// with it under the new letters.
#[test]
fn a_kill_inside_a_respelling_keeps_the_changed_file() {
    for (old, new) in [("m/Data.txt", "m/data.txt"), ("M/data.txt", "m/data.txt")] {
        for point in [Point::GameMarked, Point::GameWritten] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            {
                let data = claim(&root);
                let build = plane(&root);
                bundle(
                    &root.join("1"),
                    &data,
                    "kit",
                    &[("m.asi", b"1"), (old, b"v1 default")],
                );
                start(&data, &build).unwrap();
                fs::write(root.join("data/game/mods").join(old), b"set").unwrap();
                drop_mod(&data, "kit");
                bundle(
                    &root.join("2"),
                    &data,
                    "kit",
                    &[("m.asi", b"2"), (new, b"v2 default")],
                );
            }
            interrupted(&root, "respell", point);
            let data = claim(&root);
            let build = plane(&root);
            let mods = root.join("data/game/mods");
            let old_there = fs::symlink_metadata(mods.join(old)).is_ok();
            let new_there = fs::symlink_metadata(mods.join(new)).is_ok();
            assert!(old_there ^ new_there, "{old} {point:?}");
            let found = if old_there {
                fs::read(mods.join(old)).unwrap()
            } else {
                fs::read(mods.join(new)).unwrap()
            };
            assert_eq!(found, b"set", "{old} {point:?}");
            start(&data, &build).unwrap();
            let mut tree = game_tree(&root);
            tree.remove("m.asi");
            let seen: Vec<_> = tree
                .into_iter()
                .map(|(name, bytes)| (name, String::from_utf8(bytes).unwrap()))
                .collect();
            assert_eq!(
                seen,
                [("m/data.txt".to_owned(), "set".to_owned())],
                "{old} {point:?}"
            );
        }
    }
}

/// A newer version has a file where the old one had a folder.
#[test]
fn a_file_in_the_place_of_an_old_folder_starts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let build = plane(&root);
    bundle(&root, &data, "v1", &[("m.asi", b"1"), ("conf/x.ini", b"x")]);
    start(&data, &build).unwrap();
    drop_mod(&data, "v1");
    bundle(&root, &data, "v2", &[("m.asi", b"2"), ("conf", b"x")]);
    start(&data, &build).unwrap();
}

/// A person's file lands in the build's own `mods` after the look for such files.
#[test]
fn a_file_added_after_the_look_is_not_loaded() {
    let fixture = Fixture::new("late-file");
    let mut files = fixture.files();
    files.larp = fixture.larp_carrying(
        "v1",
        vec![super::file("Larp/bin/mods/own.asi", b"own", 0o644)],
    );
    let mut state = State::open(Folders {
        config: fixture.host().config,
        data: fixture.data.clone(),
    })
    .unwrap();
    state.settings_mut().game_folder = Some(fixture.scratch.0.join("original"));
    state.settings_mut().game_exe = Some(fixture.scratch.0.join("original/test.exe"));
    let data = state.judge().unwrap();
    let first = fixture.prepare(&files, &mut Vec::new()).unwrap();
    let own = fs::read_link(first.larp_exe.with_file_name("mods/own.asi")).unwrap();
    let late = own.with_file_name("late.asi");
    let source = fixture.scratch.0.join("beacon.asi");
    fs::write(&source, b"inert").unwrap();
    mods::inspect(&source)
        .unwrap()
        .import(&data, &Cancel::default())
        .unwrap();
    // The look itself works: a file there before it is refused.
    fs::write(&late, b"late").unwrap();
    let refused = fixture.prepare(&files, &mut Vec::new());
    assert!(
        matches!(&refused, Err(SetupError::Mods(mods::Error::Stray(at))) if *at == late),
        "{refused:?}"
    );
    fs::remove_file(&late).unwrap();
    *super::super::larp::LATE.lock().unwrap() = Some(late);
    match fixture.prepare(&files, &mut Vec::new()) {
        Ok(again) => {
            let view = again.larp_exe.with_file_name("mods");
            assert_eq!(fs::read(view.join("own.asi")).unwrap(), b"own");
            assert!(!view.join("late.asi").exists(), "the late file is loaded");
        }
        Err(error) => assert!(
            matches!(&error, SetupError::Mods(mods::Error::Stray(_))),
            "{error:?}"
        ),
    }
}

/// A person's own link beside the executable, to a folder of theirs that ends in `game/mods`.
#[test]
fn a_link_made_by_hand_to_a_folder_called_game_mods_stays() {
    let mut seen = Vec::new();
    for target in ["own/mine", "own/game/mods"] {
        for on in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let data = claim(&root);
            let build = plane(&root);
            let exe = start(&data, &build).unwrap();
            let own = root.join(target);
            fs::create_dir_all(&own).unwrap();
            fs::write(own.join("own.asi"), b"own").unwrap();
            let place = exe.with_file_name("mods");
            symlink(&own, &place).unwrap();
            if on {
                add_bundle(&root, &data);
            }
            let result = start(&data, &build);
            let refused = matches!(
                &result,
                Err(SetupError::Mods(mods::Error::OwnFolder(at))) if *at == place
            );
            let stays = fs::read_link(&place).is_ok_and(|now| now == own);
            seen.push((target, on, refused, stays));
        }
    }
    assert_eq!(
        seen,
        [
            ("own/mine", false, false, true),
            ("own/mine", true, true, true),
            ("own/game/mods", false, false, true),
            ("own/game/mods", true, true, true),
        ]
    );
}

/// The fix of finding 1 under a kill at each step of both changes.
#[test]
fn two_mods_in_turn_keep_their_own_settings_through_a_kill() {
    for point in [
        Point::GamePrepared,
        Point::GameMarked,
        Point::GameWritten,
        Point::GameDone,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("data/game/mods/config.ini");
        {
            let data = claim(&root);
            let build = plane(&root);
            bundle(
                &root,
                &data,
                "one",
                &[("one.asi", b"1"), ("config.ini", b"one default")],
            );
            start(&data, &build).unwrap();
            fs::write(&file, b"one set").unwrap();
            turn(&data, "one", false);
            bundle(
                &root,
                &data,
                "two",
                &[("config.ini", b"two default"), ("two.asi", b"2")],
            );
        }
        interrupted(&root, "there", point);
        {
            let data = claim(&root);
            let build = plane(&root);
            start(&data, &build).unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"two default", "{point:?}");
            fs::write(&file, b"two set").unwrap();
            turn(&data, "two", false);
            turn(&data, "one", true);
        }
        interrupted(&root, "back", point);
        let data = claim(&root);
        let build = plane(&root);
        start(&data, &build).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"one set", "{point:?}");
        turn(&data, "one", false);
        turn(&data, "two", true);
        start(&data, &build).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two set", "{point:?}");
    }
}

/// The same link while no mod is on, when the start folder is made anew.
#[test]
fn a_link_made_by_hand_outlives_a_new_start_folder() {
    let mut seen = Vec::new();
    for target in ["own/mine", "own/game/mods"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let exe = start(&data, &build).unwrap();
        let own = root.join(target);
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("own.asi"), b"own").unwrap();
        let place = exe.with_file_name("mods");
        symlink(&own, &place).unwrap();
        let newer = data.path().join("tools/newer");
        fs::create_dir_all(&newer).unwrap();
        fs::write(newer.join("SDL3.dll"), b"newer").unwrap();
        prepare_build(&data, &build, &newer).unwrap();
        seen.push((target, fs::read_link(&place).is_ok_and(|now| now == own)));
    }
    assert_eq!(seen, [("own/mine", true), ("own/game/mods", true)]);
}

/// What the game puts in the places SixStar wants is never deleted and never loaded.
#[test]
fn what_lies_in_a_wanted_place_is_kept_and_not_loaded() {
    for case in [
        "file at code",
        "folder at code",
        "folder at data",
        "file at folder",
        "link at folder",
        "link at data",
        "link at mods",
        "code in other letters",
        "file at mods",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        add_bundle(&root, &data);
        start(&data, &build).unwrap();
        let mods = data.path().join("game/mods");
        let away = root.join("away");
        fs::create_dir_all(&away).unwrap();
        fs::write(away.join("own.txt"), b"made by the game").unwrap();
        let folder = |at: &Path| {
            fs::create_dir_all(at).unwrap();
            fs::write(at.join("own.txt"), b"made by the game").unwrap();
        };
        let made = b"made by the game";
        match case {
            "file at code" => {
                fs::remove_file(mods.join("m.asi")).unwrap();
                fs::write(mods.join("m.asi"), made).unwrap();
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
                fs::write(mods.join("m"), made).unwrap();
            }
            "link at folder" => {
                fs::remove_dir_all(mods.join("m")).unwrap();
                symlink(&away, mods.join("m")).unwrap();
            }
            "link at data" => {
                fs::remove_file(mods.join("m/data.txt")).unwrap();
                symlink(away.join("own.txt"), mods.join("m/data.txt")).unwrap();
            }
            "link at mods" => {
                fs::remove_dir_all(&mods).unwrap();
                symlink(&away, &mods).unwrap();
            }
            "file at mods" => {
                fs::remove_dir_all(&mods).unwrap();
                fs::write(&mods, made).unwrap();
            }
            _ => fs::write(mods.join("M.ASI"), made).unwrap(),
        }
        for _ in 0..2 {
            let result = start(&data, &build);
            if let Ok(exe) = &result {
                let view = exe.with_file_name("mods");
                assert_eq!(fs::read(view.join("m.asi")).unwrap(), b"code", "{case}");
                assert_eq!(
                    fs::read(view.join("m/data.txt")).unwrap(),
                    b"v1-data",
                    "{case}"
                );
                assert!(!view.join("M.ASI").exists(), "{case}");
            }
            assert_eq!(fs::read(away.join("own.txt")).unwrap(), made, "{case}");
        }
        let game = data.path().join("game");
        assert!(holds(&game, made), "{case}: gone");
    }
}

fn holds(folder: &Path, made: &[u8]) -> bool {
    fs::read_dir(folder).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if fs::symlink_metadata(&path).unwrap().is_dir() {
            holds(&path, made)
        } else {
            fs::read(&path).is_ok_and(|bytes| bytes == made) || path.is_symlink()
        }
    })
}

/// The files that wait for local mods, by their path in the mod's own folder.
fn kept_files(root: &Path) -> Vec<(String, String)> {
    tree(&root.join("data/game/mods-kept"))
        .into_iter()
        .map(|(path, bytes)| {
            let inside = path.splitn(3, '/').nth(2).unwrap().to_owned();
            (inside, String::from_utf8(bytes).unwrap())
        })
        .collect()
}

/// Two mods name one file in other letters and are on in turn.
#[test]
fn two_mods_in_other_letters_in_turn_keep_their_own_settings() {
    for (first, second) in [
        ("Config.ini", "config.ini"),
        ("config.ini", "Config.ini"),
        ("Conf/x.ini", "conf/x.ini"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let mods = root.join("data/game/mods");
        bundle(
            &root.join("1"),
            &data,
            "one",
            &[("one.asi", b"1"), (first, b"one default")],
        );
        start(&data, &build).unwrap();
        fs::write(mods.join(first), b"one set").unwrap();
        turn(&data, "one", false);
        bundle(
            &root.join("1"),
            &data,
            "two",
            &[("two.asi", b"2"), (second, b"two default")],
        );
        start(&data, &build).unwrap();
        let two = fs::read_to_string(mods.join(second)).unwrap();
        fs::write(mods.join(second), b"two set").unwrap();
        turn(&data, "two", false);
        turn(&data, "one", true);
        start(&data, &build).unwrap();
        let one = fs::read_to_string(mods.join(first)).unwrap();
        assert_eq!(
            (two.as_str(), one.as_str()),
            ("two default", "one set"),
            "{first} {second}"
        );
    }
}

/// A mod is installed again in other letters while its changed file waits for it.
#[test]
fn a_version_in_other_letters_finds_its_waiting_file() {
    for (old, new) in [
        ("config.ini", "config.ini"),
        ("Config.ini", "config.ini"),
        ("Conf/x.ini", "conf/x.ini"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let mods = root.join("data/game/mods");
        bundle(
            &root.join("1"),
            &data,
            "one",
            &[("one.asi", b"1"), (old, b"one v1")],
        );
        start(&data, &build).unwrap();
        fs::write(mods.join(old), b"one set").unwrap();
        turn(&data, "one", false);
        bundle(
            &root.join("1"),
            &data,
            "two",
            &[("two.asi", b"2"), (old, b"two default")],
        );
        start(&data, &build).unwrap();
        drop_mod(&data, "one");
        start(&data, &build).unwrap();
        bundle(
            &root.join("2"),
            &data,
            "one",
            &[("one.asi", b"1b"), (new, b"one v2")],
        );
        turn(&data, "two", false);
        turn(&data, "one", true);
        start(&data, &build).unwrap();
        assert_eq!(
            fs::read_to_string(mods.join(new)).unwrap(),
            "one set",
            "{old} {new}"
        );
    }
}

/// An unchanged file that changes its letters gets the new version's bytes.
#[test]
fn a_version_in_other_letters_gives_an_unchanged_file_its_update() {
    for (old, new) in [("m/Data.txt", "m/data.txt"), ("M/data.txt", "m/data.txt")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        bundle(
            &root.join("1"),
            &data,
            "kit",
            &[("m.asi", b"1"), (old, b"v1 default")],
        );
        start(&data, &build).unwrap();
        drop_mod(&data, "kit");
        bundle(
            &root.join("2"),
            &data,
            "kit",
            &[("m.asi", b"2"), (new, b"v2 default")],
        );
        start(&data, &build).unwrap();
        let mut tree = game_tree(&root);
        tree.remove("m.asi");
        let seen: Vec<_> = tree
            .into_iter()
            .map(|(name, bytes)| (name, String::from_utf8(bytes).unwrap()))
            .collect();
        assert_eq!(
            seen,
            [("m/data.txt".to_owned(), "v2 default".to_owned())],
            "{old}"
        );
    }
}

/// A drive that has no rename without replacing still brings the mods in line.
#[test]
fn a_drive_without_noreplace_still_keeps_a_mods_settings() {
    for (first, second) in [("config.ini", "config.ini"), ("Config.ini", "config.ini")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let mods = root.join("data/game/mods");
        bundle(
            &root.join("1"),
            &data,
            "one",
            &[("one.asi", b"1"), (first, b"one default")],
        );
        start(&data, &build).unwrap();
        fs::write(mods.join(first), b"one set").unwrap();
        turn(&data, "one", false);
        bundle(
            &root.join("1"),
            &data,
            "two",
            &[("two.asi", b"2"), (second, b"two default")],
        );
        fault::deny(
            RenameFlags::NOREPLACE.union(RenameFlags::EXCHANGE),
            Errno::INVAL,
        );
        let played = start(&data, &build);
        let again = start(&data, &build);
        fault::reset();
        assert!(
            played.is_ok() && again.is_ok(),
            "{first} {second}: {played:?} {again:?}"
        );
        assert_eq!(
            kept_files(&root),
            [(second.to_owned(), "one set".to_owned())],
            "{first} {second}"
        );
        assert_eq!(
            fs::read_to_string(mods.join(second)).unwrap(),
            "two default",
            "{first} {second}"
        );
    }
}

/// `tools` is a link to another drive, and the data folder is moved by hand.
#[test]
fn a_moved_data_folder_whose_tools_is_a_link_keeps_its_mods_link() {
    let mut seen = Vec::new();
    for on in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let first = root.join("first");
        let second = root.join("second");
        fs::create_dir_all(first.join("data")).unwrap();
        fs::create_dir_all(&second).unwrap();
        let big = root.join("big/tools");
        fs::create_dir_all(&big).unwrap();
        let build = |home: &Path| {
            let mut build = plane(home);
            build.root = big.join("plane");
            build
        };
        {
            let data = claim(&first);
            drop(fs::remove_dir(first.join("data/tools")));
            symlink(&big, first.join("data/tools")).unwrap();
            add_bundle(&first, &data);
            prepare_build(&data, &build(&first), &big).unwrap();
            assert_eq!(game_tree(&first).len(), 3);
        }
        fs::rename(first.join("data"), second.join("data")).unwrap();
        let data = claim(&second);
        if !on {
            let store = Store::read(data.path()).unwrap();
            mods::set_enabled(&data, &store.installed()[0], false).unwrap();
        }
        let played = prepare_build(&data, &build(&second), &big);
        let leads = played
            .as_ref()
            .ok()
            .and_then(|exe| fs::read_link(exe.with_file_name("mods")).ok());
        seen.push((
            on,
            played.map(|_| ()).map_err(|error| error.to_string()),
            leads,
        ));
    }
    assert!(seen.iter().all(|(_, played, _)| played.is_ok()), "{seen:?}");
    let old = |path: &PathBuf| path.to_string_lossy().contains("/first/");
    assert!(
        !seen
            .iter()
            .any(|(_, _, leads)| leads.as_ref().is_some_and(old)),
        "{seen:?}"
    );
}

/// A local mod's next version in another folder finds its changed file.
#[test]
fn a_local_mod_in_another_folder_keeps_its_settings() {
    for (code, first, second) in [
        ("kit.asi", "kit-1.0", "kit-1.1"),
        ("kit.dll", "plug-1.0", "plug-1.1"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let mods = root.join("data/game/mods");
        bundle(
            &root.join("1"),
            &data,
            first,
            &[(code, b"1"), ("kit.ini", b"v1 default")],
        );
        start(&data, &build).unwrap();
        fs::write(mods.join("kit.ini"), b"set").unwrap();
        drop_mod(&data, first);
        bundle(
            &root.join("1"),
            &data,
            second,
            &[(code, b"2"), ("kit.ini", b"v2 default")],
        );
        start(&data, &build).unwrap();
        assert_eq!(
            fs::read_to_string(mods.join("kit.ini")).unwrap(),
            "set",
            "{code}"
        );
    }
}

/// Two different mods that a person added have code files of one name. The new one starts with a
/// copy of the other's settings, and from then on each has its own.
#[test]
fn two_added_mods_with_one_code_name_each_keep_their_settings() {
    for code in ["main.asi", "main.dll"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let file = root.join("data/game/mods/config.ini");
        let read = || fs::read_to_string(&file).unwrap();
        bundle(
            &root,
            &data,
            "one",
            &[(code, b"1"), ("config.ini", b"one default")],
        );
        start(&data, &build).unwrap();
        fs::write(&file, b"one set").unwrap();
        turn(&data, "one", false);
        bundle(
            &root,
            &data,
            "two",
            &[(code, b"2"), ("config.ini", b"two default")],
        );
        start(&data, &build).unwrap();
        assert_eq!(read(), "one set", "{code}: the new one starts with a copy");
        fs::write(&file, b"two set").unwrap();
        turn(&data, "two", false);
        turn(&data, "one", true);
        start(&data, &build).unwrap();
        assert_eq!(read(), "one set", "{code}: the first one keeps its own");
        turn(&data, "one", false);
        turn(&data, "two", true);
        start(&data, &build).unwrap();
        assert_eq!(read(), "two set", "{code}: the new one keeps its own");
    }
}

/// A kill while a next version gets its copies leaves it with all of them, and the old version with
/// its own.
#[test]
fn a_kill_while_a_next_version_gets_its_copies_loses_no_setting() {
    for point in [Point::GamePrepared, Point::GameMarked, Point::GameWritten] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mods = root.join("data/game/mods");
        let read = || ["a.ini", "b.ini"].map(|name| fs::read_to_string(mods.join(name)).unwrap());
        {
            let data = claim(&root);
            let build = plane(&root);
            for (name, text) in [("kit-1.0", b"v1"), ("kit-1.1", b"v2")] {
                bundle(
                    &root,
                    &data,
                    name,
                    &[("kit.asi", text), ("a.ini", text), ("b.ini", text)],
                );
            }
            start(&data, &build).unwrap();
            fs::write(mods.join("a.ini"), b"a set").unwrap();
            fs::write(mods.join("b.ini"), b"b set").unwrap();
            turn(&data, "kit-1.0", false);
            turn(&data, "kit-1.1", true);
        }
        interrupted(&root, "copy", point);
        let data = claim(&root);
        let build = plane(&root);
        start(&data, &build).unwrap();
        assert_eq!(read(), ["a set", "b set"], "{point:?}");
        fs::write(mods.join("a.ini"), b"a new").unwrap();
        turn(&data, "kit-1.1", false);
        turn(&data, "kit-1.0", true);
        start(&data, &build).unwrap();
        assert_eq!(read(), ["a set", "b set"], "{point:?}");
    }
}

/// Of several older versions the next one takes the settings changed last.
#[test]
fn a_next_version_starts_with_the_settings_changed_last() {
    for (first, second) in [("kit-1.0", "kit-1.1"), ("kit-1.1", "kit-1.0")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let file = root.join("data/game/mods/kit.ini");
        let now = SystemTime::now();
        for (name, text, later) in [(first, "older", 0), (second, "newer", 10)] {
            bundle(
                &root,
                &data,
                name,
                &[("kit.asi", name.as_bytes()), ("kit.ini", b"default")],
            );
            start(&data, &build).unwrap();
            fs::write(&file, text).unwrap();
            fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(now + Duration::from_secs(later))
                .unwrap();
            turn(&data, name, false);
        }
        bundle(
            &root,
            &data,
            "kit-1.2",
            &[("kit.asi", b"code"), ("kit.ini", b"default")],
        );
        start(&data, &build).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "newer", "{second}");
    }
}

/// Each version lies in a folder of one name. The third gets the name of the first, which is removed
/// by then, and not its old settings.
#[test]
fn a_third_version_starts_with_the_settings_of_the_second() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let build = plane(&root);
    let file = root.join("data/game/mods/kit.ini");
    let add = |version: &str| {
        bundle(
            &root.join(version),
            &data,
            "kit",
            &[("kit.asi", version.as_bytes()), ("kit.ini", b"default")],
        );
    };
    add("1");
    start(&data, &build).unwrap();
    fs::write(&file, b"first set").unwrap();
    add("2");
    turn(&data, "kit", false);
    turn(&data, "kit (2)", true);
    start(&data, &build).unwrap();
    fs::write(&file, b"second set").unwrap();
    drop_mod(&data, "kit");
    add("3");
    turn(&data, "kit (2)", false);
    turn(&data, "kit", true);
    start(&data, &build).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "second set");
}

/// The disk is full while a next version gets its copies, and the old version is played once more
/// before the next one is tried again.
#[test]
fn a_next_version_whose_first_start_was_cut_still_gets_every_setting() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let build = plane(&root);
    let mods = root.join("data/game/mods");
    for (name, text) in [("kit-1.0", b"v1"), ("kit-1.1", b"v2")] {
        bundle(
            &root,
            &data,
            name,
            &[("aa.asi", text), ("a.ini", text), ("b.ini", text)],
        );
    }
    start(&data, &build).unwrap();
    fs::write(mods.join("a.ini"), b"a set").unwrap();
    fs::write(mods.join("b.ini"), b"b set").unwrap();
    turn(&data, "kit-1.0", false);
    turn(&data, "kit-1.1", true);
    fault::reset();
    fault::fail_full_at(Point::GameDone);
    let cut = start(&data, &build).is_err();
    fault::reset();
    assert!(cut);
    turn(&data, "kit-1.1", false);
    turn(&data, "kit-1.0", true);
    start(&data, &build).unwrap();
    fs::write(mods.join("a.ini"), b"a last").unwrap();
    turn(&data, "kit-1.0", false);
    turn(&data, "kit-1.1", true);
    start(&data, &build).unwrap();
    assert_eq!(
        ["a.ini", "b.ini"].map(|name| fs::read_to_string(mods.join(name)).unwrap()),
        ["a last", "b set"]
    );
}

/// A person deletes a settings file to get the mod's defaults back while an older version keeps
/// changed ones.
#[test]
fn a_settings_file_deleted_by_hand_comes_back_with_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let build = plane(&root);
    let file = root.join("data/game/mods/kit.ini");
    bundle(
        &root,
        &data,
        "kit-1.0",
        &[("kit.asi", b"1"), ("kit.ini", b"v1 default")],
    );
    start(&data, &build).unwrap();
    fs::write(&file, b"set").unwrap();
    drop_mod(&data, "kit-1.0");
    bundle(
        &root,
        &data,
        "kit-1.1",
        &[("kit.asi", b"2"), ("kit.ini", b"v2 default")],
    );
    start(&data, &build).unwrap();
    fs::remove_file(&file).unwrap();
    start(&data, &build).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "v2 default");
    turn(&data, "kit-1.1", false);
    start(&data, &build).unwrap();
    turn(&data, "kit-1.1", true);
    start(&data, &build).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "v2 default");
}

/// Two files of one folder wait, each under the letters that the mod in its place gave the folder.
#[test]
fn files_that_wait_in_two_spellings_of_their_folder_both_come_back() {
    for (two, three) in [("Conf/x.ini", "conf/y.ini"), ("conf/x.ini", "Conf/y.ini")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let folder = root.join("data/game/mods/Conf");
        bundle(
            &root,
            &data,
            "one",
            &[
                ("one.asi", b"1"),
                ("Conf/x.ini", b"default"),
                ("Conf/y.ini", b"default"),
            ],
        );
        start(&data, &build).unwrap();
        fs::write(folder.join("x.ini"), b"x set").unwrap();
        fs::write(folder.join("y.ini"), b"y set").unwrap();
        turn(&data, "one", false);
        for (name, code, file) in [("two", "two.asi", two), ("three", "three.asi", three)] {
            bundle(&root, &data, name, &[(code, b"code"), (file, b"other")]);
            start(&data, &build).unwrap();
            turn(&data, name, false);
        }
        turn(&data, "one", true);
        start(&data, &build).unwrap();
        assert_eq!(
            ["x.ini", "y.ini"].map(|name| fs::read_to_string(folder.join(name)).unwrap()),
            ["x set", "y set"],
            "{two} {three}"
        );
    }
}

/// A file already lies in the place where a mod's changed file is to wait, also on a drive that has
/// no rename without replacing.
#[test]
fn a_changed_file_never_replaces_one_that_waits() {
    for denied in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let game = root.join("data/game");
        let file = game.join("mods/config.ini");
        bundle(
            &root,
            &data,
            "one",
            &[("one.asi", b"1"), ("config.ini", b"one default")],
        );
        start(&data, &build).unwrap();
        fs::write(&file, b"set").unwrap();
        let place = fs::read_dir(game.join("mods-kept"))
            .unwrap()
            .flat_map(|code| fs::read_dir(code.unwrap().path()).unwrap())
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::write(place.join("config.ini"), b"put back by hand").unwrap();
        turn(&data, "one", false);
        bundle(
            &root,
            &data,
            "two",
            &[("two.asi", b"2"), ("config.ini", b"two default")],
        );
        if denied {
            fault::deny(
                RenameFlags::NOREPLACE.union(RenameFlags::EXCHANGE),
                Errno::INVAL,
            );
        }
        let played = start(&data, &build);
        fault::reset();
        assert!(played.is_ok(), "{denied}: {played:?}");
        assert_eq!(
            kept_files(&root),
            [("config.ini".to_owned(), "put back by hand".to_owned())],
            "{denied}"
        );
        assert_eq!(
            fs::read(game.join("mods-set-aside/config.ini")).unwrap(),
            b"set",
            "{denied}"
        );
    }
}

/// A newer version has a file where the old one had folders within.
#[test]
fn a_file_in_the_place_of_nested_folders_starts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let build = plane(&root);
    bundle(
        &root,
        &data,
        "v1",
        &[("m.asi", b"1"), ("conf/sub/x.ini", b"x")],
    );
    start(&data, &build).unwrap();
    drop_mod(&data, "v1");
    bundle(&root, &data, "v2", &[("m.asi", b"2"), ("conf", b"x")]);
    start(&data, &build).unwrap();
    assert_eq!(fs::read(root.join("data/game/mods/conf")).unwrap(), b"x");
}

/// A version has a folder where the waiting file of the old one lies, and the other way round.
#[test]
fn a_folder_in_the_place_of_a_waiting_file_starts() {
    for (old, new) in [("conf", "conf/x.ini"), ("conf/x.ini", "conf")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let build = plane(&root);
        let mods = root.join("data/game/mods");
        bundle(
            &root.join("1"),
            &data,
            "one",
            &[("one.asi", b"1"), (old, b"one v1")],
        );
        start(&data, &build).unwrap();
        fs::write(mods.join(old), b"one set").unwrap();
        turn(&data, "one", false);
        bundle(
            &root.join("1"),
            &data,
            "two",
            &[("two.asi", b"2"), (old, b"two default")],
        );
        start(&data, &build).unwrap();
        drop_mod(&data, "one");
        bundle(
            &root.join("2"),
            &data,
            "one",
            &[("one.asi", b"1b"), (new, b"one v2")],
        );
        turn(&data, "two", false);
        turn(&data, "one", true);
        start(&data, &build).unwrap();
        start(&data, &build).unwrap();
        assert!(
            holds(&root.join("data/game/mods-kept"), b"one set"),
            "{old} {new}"
        );
    }
}

/// The changed file beside the game's file of other letters is the one the mod keeps.
#[test]
fn the_changed_file_beside_the_games_other_letters_is_kept() {
    let names = ["Data.txt", "DATA.txt", "dATA.txt", "DaTa.txt"];
    for old in names {
        for other in names.into_iter().filter(|other| *other != old) {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let data = claim(&root);
            let build = plane(&root);
            let mods = root.join("data/game/mods");
            let (old_at, other_at) = (format!("m/{old}"), format!("m/{other}"));
            bundle(
                &root.join("2"),
                &data,
                "kit",
                &[("kit.asi", b"1"), (&old_at, b"v1")],
            );
            start(&data, &build).unwrap();
            fs::write(mods.join(&old_at), b"set").unwrap();
            fs::write(mods.join(&other_at), b"game").unwrap();
            start(&data, &build).unwrap();
            drop_mod(&data, "kit");
            bundle(
                &root.join("3"),
                &data,
                "kit",
                &[("kit.asi", b"2"), ("m/data.txt", b"v2")],
            );
            start(&data, &build).unwrap();
            assert_eq!(
                fs::read_to_string(mods.join("m/data.txt")).unwrap(),
                "set",
                "{old} {other}"
            );
            assert_eq!(
                fs::read_to_string(mods.join(&other_at)).unwrap(),
                "game",
                "{old} {other}"
            );
        }
    }
}

/// A kill at each step of putting a waiting file back leaves the setting with its mod.
#[test]
fn a_kill_after_a_waiting_file_is_back_keeps_its_settings() {
    for point in [Point::GamePrepared, Point::GameMarked, Point::GameWritten] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mods = root.join("data/game/mods");
        {
            let data = claim(&root);
            let build = plane(&root);
            bundle(
                &root.join("1"),
                &data,
                "one",
                &[("one.asi", b"1"), ("config.ini", b"one default")],
            );
            start(&data, &build).unwrap();
            fs::write(mods.join("config.ini"), b"one set").unwrap();
            turn(&data, "one", false);
            bundle(
                &root.join("1"),
                &data,
                "two",
                &[("two.asi", b"2"), ("config.ini", b"two default")],
            );
            start(&data, &build).unwrap();
            turn(&data, "two", false);
            turn(&data, "one", true);
        }
        interrupted(&root, "back", point);
        let data = claim(&root);
        let build = plane(&root);
        start(&data, &build).unwrap();
        assert_eq!(
            fs::read_to_string(mods.join("config.ini")).unwrap(),
            "one set",
            "{point:?}"
        );
    }
}
