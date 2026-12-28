use super::{Fixture, SetupError, fs, prepare_build, snapshot, symlink};
use crate::engine::builds::Installed;
use crate::engine::fetch::Cancel;
use crate::engine::mods::publish::fault::{self, Point};
use crate::engine::mods::{self, Store};
use crate::engine::state::{DataFolder, Folders, State};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    visit(&root.join("data/game/mods"), "", &mut out);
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
