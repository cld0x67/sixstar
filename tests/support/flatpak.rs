//! Whether the tests of the program itself run inside a Flatpak sandbox, which the program knows by
//! one file at the root alone.

use std::fs;
use std::path::Path;

/// Whether the computer whose root is `root` counts as a Flatpak sandbox: by the marker's own
/// metadata, as the program decides it, so that a link that leads nowhere counts too.
pub(crate) fn is_flatpak(root: &Path) -> bool {
    fs::symlink_metadata(root.join(".flatpak-info")).is_ok()
}

#[test]
fn the_marker_counts_by_its_own_metadata() {
    let root = tempfile::tempdir().expect("a folder for the test");
    let marker = root.path().join(".flatpak-info");
    assert!(!is_flatpak(root.path()), "no marker");
    fs::write(&marker, "[Application]\n").expect("write the marker");
    assert!(is_flatpak(root.path()), "a marker");
    fs::remove_file(&marker).expect("take the marker away");
    std::os::unix::fs::symlink("nowhere", &marker).expect("link the marker");
    assert!(is_flatpak(root.path()), "a link that leads nowhere");
}
