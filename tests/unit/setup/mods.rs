use super::{Fixture, fs, snapshot, symlink};
use crate::engine::fetch::Cancel;
use crate::engine::mods;
use crate::engine::state::{Folders, State};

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
