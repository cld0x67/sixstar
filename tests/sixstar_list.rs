//! Drives the `sixstar-list` command as a user does.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

const PROGRAM: &str = env!("CARGO_BIN_EXE_sixstar-list");

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("sixstar-list-cli-{name}-{}", process::id()));
        if path.exists() {
            fs::remove_dir_all(&path).expect("remove the old folder");
        }
        fs::create_dir_all(&path).expect("make the folder");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let output = Command::new(PROGRAM)
        .args(args)
        .output()
        .expect("start sixstar-list");
    (
        output.status.code(),
        String::from_utf8(output.stdout).expect("UTF-8 on stdout"),
        String::from_utf8(output.stderr).expect("UTF-8 on stderr"),
    )
}

#[test]
fn help_lists_the_tool_and_its_options() {
    let (code, stdout, stderr) = run(&["--help"]);
    assert_eq!(code, Some(0));
    assert_eq!(stderr, "");
    for piece in [
        "sixstar-list",
        "--out",
        "--before",
        "--key",
        "--signing-key",
        "serial",
    ] {
        assert!(stdout.contains(piece), "{piece} is missing from:\n{stdout}");
    }
}

#[test]
fn a_hand_typed_serial_is_refused_on_stderr() {
    let folder = Folder::new("serial");
    let draft = folder.path().join("draft.json");
    fs::write(
        &draft,
        r#"{"format":1,"serial":2,"date":"2026-12-15","stale_after":"2027-03-15","next_key":"","launcher":{},"larp":[],"proton":{},"umu":{},"sdl3":{},"d3dcompiler":{},"presets":[],"fixes":[]}"#,
    )
    .unwrap();
    let out = folder.path().join("out");
    let (code, stdout, stderr) = run(&[draft.to_str().unwrap(), "--out", out.to_str().unwrap()]);
    assert_eq!(code, Some(1));
    assert_eq!(stdout, "");
    assert_eq!(
        stderr,
        "error: the draft has a serial: sixstar-list raises the serial itself\n"
    );
    assert!(!out.join("sixstar.json").exists());
}

#[test]
fn a_missing_draft_is_named_on_stderr() {
    let folder = Folder::new("missing");
    let draft = folder.path().join("no-such-draft.json");
    let out = folder.path().join("out");
    let (code, stdout, stderr) = run(&[draft.to_str().unwrap(), "--out", out.to_str().unwrap()]);
    assert_eq!(code, Some(1));
    assert_eq!(stdout, "");
    assert!(
        stderr.starts_with(&format!(
            "error: cannot read the draft {}: ",
            draft.display()
        )),
        "{stderr}"
    );
    assert!(stderr.ends_with('\n'));
}

#[test]
fn an_unknown_option_gets_the_usage_on_stderr() {
    let (code, stdout, stderr) = run(&["--no-such-option"]);
    assert_eq!(code, Some(2));
    assert_eq!(stdout, "");
    assert!(
        stderr.contains("unexpected argument '--no-such-option' found"),
        "{stderr}"
    );
    assert!(stderr.contains("Usage: sixstar-list"), "{stderr}");
}
