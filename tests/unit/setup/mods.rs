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
