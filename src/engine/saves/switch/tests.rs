pub(in crate::engine::saves) mod safety;

use std::fs;

use super::{Switch, Tree};
use crate::engine::find::CONFIG_FILE;
use crate::engine::saves::{Build, Kind, Saves};
use crate::engine::state::{Folders, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Cut {
    Staging,
    Safety,
    Copied,
    Recorded,
    Moved,
    Installed,
    Verified,
    Published,
    Cleaning,
}

fn chosen_game(folders: &Folders) -> State {
    let mut state = State::open(folders.clone()).unwrap();
    let game = folders.config.with_file_name("game");
    state.settings_mut().game_folder = Some(game.clone());
    state.settings_mut().game_exe = Some(game.join("start.exe"));
    state
}

fn open(folders: &Folders) -> Saves {
    let mut state = chosen_game(folders);
    Saves::open(state.judge().unwrap(), state.settings()).unwrap()
}

#[test]
fn reopening_at_every_switch_boundary_preserves_bytes_or_exact_absence() {
    for (private, absent) in [(false, false), (false, true), (true, false), (true, true)] {
        for cut in [
            Cut::Staging,
            Cut::Safety,
            Cut::Copied,
            Cut::Recorded,
            Cut::Moved,
            Cut::Installed,
            Cut::Verified,
            Cut::Published,
            Cut::Cleaning,
        ] {
            let root = tempfile::tempdir().unwrap();
            let folders = Folders {
                config: root.path().join("config"),
                data: root.path().join("data"),
            };
            let game = root.path().join("game");
            fs::create_dir_all(&game).unwrap();
            fs::write(game.join(CONFIG_FILE), b"<Game/>").unwrap();
            fs::write(game.join("start.exe"), b"MZ").unwrap();
            let mut store = open(&folders);
            store.set.private = private;
            let title = store.title();
            fs::create_dir_all(title.join("saves")).unwrap();
            let slot = title.join("saves/slot");
            fs::write(&slot, b"wanted").unwrap();
            let build = Build::official("v3");
            let chosen = store.backup(&build, Kind::Manual).unwrap().unwrap();
            if absent {
                fs::remove_dir_all(store.root()).unwrap();
            } else {
                fs::write(&slot, b"original").unwrap();
            }
            let stage = store.base().join("staging");
            let disk = &store.disk;
            disk.begin().unwrap();
            disk.create(&stage).unwrap();
            let safety = (!absent && cut >= Cut::Safety).then(|| {
                store
                    .stage_backup(&build, Kind::Safety, &stage.join("safety"))
                    .unwrap()
                    .identity()
            });
            let new = stage.join("new");
            let leaf = if absent {
                new.join("00000000")
            } else {
                new.clone()
            };
            if cut >= Cut::Copied {
                if absent {
                    disk.create(&new).unwrap();
                }
                Tree::copy(disk, &chosen.contents(), &leaf).unwrap();
            }
            if cut >= Cut::Recorded {
                let switch = Switch {
                    set: store.set.clone(),
                    absent: if absent { 2 } else { 0 },
                    original: store.active().unwrap(),
                    replacement: chosen.verify(disk).unwrap(),
                    installed: crate::engine::find::identity(&new).unwrap().1,
                    parent: disk
                        .id(title.ancestors().nth(if absent { 2 } else { 1 }).unwrap())
                        .unwrap(),
                    work: disk.id(&stage).unwrap(),
                    previous: (!absent).then(|| disk.id(&title).unwrap()),
                    chosen: Some(chosen.identity()),
                    safety,
                    named: None,
                };
                let digest = disk.record(&stage.join("switch.json"), &switch).unwrap();
                let work = store.base().join(format!("switch-{digest}"));
                disk.rename(&stage, &work).unwrap();
                if !absent && cut >= Cut::Moved {
                    disk.rename(&title, &work.join("old")).unwrap();
                }
                if cut >= Cut::Installed {
                    disk.rename(
                        &work.join("new"),
                        &switch.destination(store.data.path()).unwrap(),
                    )
                    .unwrap();
                }
                if cut >= Cut::Verified {
                    switch.replacement.verify(disk, &title).unwrap();
                    let verified = store.base().join(format!("verified-{digest}"));
                    disk.rename(&work, &verified).unwrap();
                    if cut >= Cut::Published
                        && let Some(id) = switch.safety
                    {
                        store.publish_safety(&verified.join("safety"), &id).unwrap();
                    }
                    if cut == Cut::Cleaning {
                        disk.rename_file(
                            &verified.join("switch.json"),
                            &store.base().join(format!("restored-{digest}.json")),
                        )
                        .unwrap();
                        disk.rename(&verified, &store.base().join("finished"))
                            .unwrap();
                    }
                }
            }
            drop(store);
            for pass in 0..2 {
                let mut reopened = open(&folders);
                reopened.set.private = private;
                let inventory = reopened.inspect().unwrap();
                assert_eq!(inventory.missing, private && absent && cut < Cut::Verified);
                assert_eq!(inventory.recovered, pass == 0, "{cut:?}");
                if cut >= Cut::Verified {
                    assert_eq!(fs::read(&slot).unwrap(), b"wanted");
                } else if absent {
                    assert!(!reopened.root().try_exists().unwrap(), "{cut:?}");
                } else {
                    assert_eq!(fs::read(&slot).unwrap(), b"original");
                }
                let kept = 1 + usize::from(!absent && cut >= Cut::Verified);
                assert_eq!(inventory.backups.len(), kept);
            }
        }
    }
}
