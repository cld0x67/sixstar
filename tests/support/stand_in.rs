//! A program of the tests' own that stands in for another one. It is built once for the host, and
//! every test that starts it shares it, whether they run as threads of one process or as processes
//! of their own.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

/// How long the shared name may be refused to a finished program before that fails the test.
/// Windows refuses it now and then with no other test near the file (CI, 2026-12-22).
const REFUSED: Duration = Duration::from_secs(20);

/// The program that rustc makes of `source`, a path in the repository, with `flags`. Both decide
/// its name, so that an edit builds it anew.
pub(crate) fn built(source: &str, name: &str, flags: &[&str]) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(source);
    let text = fs::read(&source).expect("read the stand-in's source");
    let key = flags
        .iter()
        .flat_map(|flag| flag.bytes())
        .chain(text)
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    let shared = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{key:016x}.exe"));
    build_once(&shared, |unfinished| {
        let status = Command::new("rustc")
            .args(["--edition", "2024"])
            .args(flags)
            .arg("-o")
            .arg(unfinished)
            .arg(&source)
            .status()
            .expect("start rustc");
        assert!(status.success(), "rustc: {status}");
    });
    shared
}

/// Has `build` write the file at `shared` unless it is there. Each caller builds in a folder of its
/// own, and the first finished file gets the shared name for good: nothing replaces a program that
/// another test may be copying.
pub(crate) fn build_once(shared: &Path, build: impl FnOnce(&Path)) {
    if shared.is_file() {
        return;
    }
    let beside = shared.parent().expect("the folder of the shared file");
    let folder = tempfile::tempdir_in(beside).expect("a folder to build in");
    let unfinished = folder.path().join("stand-in.exe");
    build(&unfinished);
    let finished = Instant::now();
    while let Err(error) = fs::hard_link(&unfinished, shared) {
        if shared.is_file() {
            return;
        }
        assert!(
            finished.elapsed() < REFUSED,
            "{} is refused its name: {error}",
            shared.display()
        );
        thread::sleep(Duration::from_millis(50));
    }
}
