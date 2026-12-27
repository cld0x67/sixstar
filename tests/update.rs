//! Sees `engine::update` as the released program does, with the list it was built with. The asking
//! itself is in the unit tests in `tests/unit/update/`, because their servers have no HTTPS.

use std::fs;
use std::path::Path;
use std::process;

use sixstar::engine::list::{CardMaker, Lists};
use sixstar::engine::update::{
    Before, Installation, RelaunchError, Running, Unclear, Updates, first_usable_state, relaunch,
    window_started,
};

#[test]
fn with_no_check_the_start_uses_the_built_in_list() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("update-{}", process::id()));
    fs::create_dir_all(&folder).unwrap();
    let lists = Lists::open(&folder);
    let updates = Updates::start(lists, &folder, Some(CardMaker::Amd), false, |_| {}).unwrap();

    let using = updates.for_start();
    let larp = using.larp.map(|larp| larp.version);
    // The built-in list names no larp for macOS.
    #[cfg(target_os = "macos")]
    let expected: (Option<&str>, &str) = (None, "GE-Proton11-19");
    #[cfg(not(target_os = "macos"))]
    let expected: (Option<&str>, &str) = (Some("v1.3.1"), "GE-Proton11-19");
    assert_eq!((larp.as_deref(), using.proton.version.as_str()), expected);
    assert_eq!(using.before, Before::default());
    assert_eq!(updates.offers(), []);
    assert_eq!(updates.checked_at(), None);
    drop(updates);
    fs::remove_dir_all(&folder).unwrap();
}

fn scratch(name: &str) -> std::path::PathBuf {
    let root =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("update-{name}-{}", process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).expect("remove the old folder");
    }
    fs::create_dir_all(&root).expect("make the folder");
    root
}

#[test]
fn the_running_file_is_classified_and_no_record_means_nothing_to_retire_or_relaunch() {
    let root = scratch("self-update-public");
    let app = root.join("app");
    let config = root.join("config");
    fs::create_dir_all(&app).unwrap();
    fs::create_dir_all(&config).unwrap();
    let launcher = app.join("sixstar.AppImage");
    fs::write(&launcher, b"stand-in").unwrap();
    let running = Running::at(&launcher).unwrap();
    assert_eq!(
        running.installation(),
        Installation::Replaceable {
            path: launcher.clone()
        }
    );
    let linked = root.join("linked");
    fs::hard_link(&launcher, &linked).unwrap();
    assert!(matches!(
        running.installation(),
        Installation::Unclear {
            reason: Unclear::Linked,
            ..
        }
    ));
    fs::remove_file(&linked).unwrap();

    window_started(&config, &running).unwrap();
    first_usable_state(&config, &running).unwrap();
    assert!(matches!(relaunch(&config), Err(RelaunchError::NoRecord)));
    assert_eq!(fs::read(&launcher).unwrap(), b"stand-in");
    let entries: Vec<String> = fs::read_dir(&config)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, Vec::<String>::new());
    fs::remove_dir_all(&root).unwrap();
}
