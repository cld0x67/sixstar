use std::ffi::OsStr;
use std::path::PathBuf;

use sixstar::engine::launch::Start;

pub(crate) fn executable(start: &Start) -> PathBuf {
    let key = start
        .batch_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("\"%")?
                .split_once("%\" run ")
                .map(|pair| pair.0)
        })
        .expect("the executable the batch file starts");
    let path = &start.variables[OsStr::new(key)];
    PathBuf::from(
        path.to_str()
            .expect("Unicode")
            .strip_prefix("Z:")
            .expect("Wine's host drive")
            .replace('\\', "/"),
    )
}
