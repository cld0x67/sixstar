use super::{Fixture, fs, snapshot};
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
        &fixture.data,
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
