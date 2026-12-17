//! Sees `engine::update` as the released program does, with the list it was built with. The asking
//! itself is in the unit tests in `tests/unit/update/`, because their servers have no HTTPS.

use std::fs;
use std::path::Path;
use std::process;

use sixstar::engine::list::{CardMaker, Lists};
use sixstar::engine::update::{Before, Updates};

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
