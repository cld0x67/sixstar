mod ending;
mod growing;
mod hard;
mod larp;
mod memory;
mod ran;
mod report;

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// A folder of the test's own and the path of a log in it that is not there yet.
fn log() -> (TempDir, PathBuf) {
    let folder = TempDir::with_prefix("watch").expect("make the temp folder");
    let log = folder.path().join("play.log");
    (folder, log)
}

fn append(log: &Path, bytes: impl AsRef<[u8]>) {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .expect("open the log")
        .write_all(bytes.as_ref())
        .expect("write the log");
}
