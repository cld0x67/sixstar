//! What the program is built with.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sixstar::engine::list::{Lists, Refused};

use crate::bench::{Folder, Key, list};

#[test]
fn program_carries_a_list_and_trusts_no_key_of_a_test() {
    let folder = Folder::new();
    let mut lists = Lists::open(folder.path());
    assert!(lists.refused_at_start().is_none());
    let current = lists.current();
    assert_eq!(current.left_out, []);
    assert_eq!(current.proton.version, "GE-Proton11-19");
    assert_eq!(
        current.hosts,
        vec![
            "https://raw.githubusercontent.com/cld0x67/sixstar/list/".to_owned(),
            "https://git.gtahub.st/cloudy/sixstar/raw/branch/list/".to_owned(),
            "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path="
                .to_owned(),
            "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=".to_owned()
        ]
    );
    for larp in &current.larp {
        assert_eq!(
            larp.file.addresses.len(),
            2,
            "{}",
            larp.file.addresses.len()
        );
        assert!(
            larp.file.addresses[0]
                .starts_with("https://git.larpcity.xyz/larpcity/larp/releases/download/v1.3.1/"),
            "{}",
            larp.file.addresses[0]
        );
        assert!(
            larp.file.addresses[1]
                .starts_with("https://github.com/larpcity/larp/releases/download/v1.3.1/"),
            "{}",
            larp.file.addresses[1]
        );
    }
    assert_eq!(current.proton.files[0].addresses.len(), 1);
    for file in &current.umu.files {
        assert_eq!(file.addresses.len(), 1);
    }
    assert_eq!(current.d3dcompiler.files[0].addresses.len(), 1);
    assert_eq!(
        current.sdl3.files[0].addresses,
        vec![
            "https://github.com/libsdl-org/SDL/releases/download/release-3.4.22/SDL3-3.4.22-win32-x64.zip".to_owned(),
            "https://libsdl.org/release/SDL3-3.4.22-win32-x64.zip".to_owned()
        ]
    );
    let text = list(11).to_string();
    let refused = lists.accept(text.as_bytes(), &Key::new().sign(text.as_bytes()));
    assert!(matches!(refused, Err(Refused::ForeignKey)), "{refused:?}");
}

/// The module that holds the key and the list.
fn module() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/list/built_in.rs")
}

/// Compiles the module the way a build with these settings does.
fn build(optimised: bool, environment: &[(&str, &str)]) -> Result<(), String> {
    build_module(&module(), optimised, environment)
}

fn build_module(
    module: &Path,
    optimised: bool,
    environment: &[(&str, &str)],
) -> Result<(), String> {
    let folder = Folder::new();
    let program = folder.path().join("program.rs");
    let source = format!("#[path = {module:?}]\nmod built_in;\n");
    fs::write(&program, source).unwrap();
    let output = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .args(["--edition=2024", "--crate-type=lib", "--emit=metadata"])
        .arg(format!("-Copt-level={}", if optimised { 3 } else { 0 }))
        .arg("--out-dir")
        .arg(folder.path())
        .arg(&program)
        .env_remove("SIXSTAR_TEST_KEY")
        .env_remove("SIXSTAR_RELEASE")
        .envs(environment.iter().copied())
        .output()
        .unwrap();
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8(output.stderr).unwrap())
    }
}

#[test]
fn build_for_people_refuses_a_test_key() {
    let key = [("SIXSTAR_TEST_KEY", "RWQtest")];
    assert_eq!(build(false, &key), Ok(()));
    assert_eq!(build(true, &[]), Ok(()));
    let reason = "this build carries the maker's key: unset SIXSTAR_TEST_KEY";
    let refused = build(true, &key).unwrap_err();
    assert!(refused.contains(reason), "{refused}");
    let package = [("SIXSTAR_RELEASE", "1"), key[0]];
    let refused = build(false, &package).unwrap_err();
    assert!(refused.contains(reason), "{refused}");
}

#[test]
fn package_refuses_placeholder_files() {
    let release = [("SIXSTAR_RELEASE", "1")];
    assert_eq!(build(true, &release), Ok(()));
    let folder = Folder::new();
    let copy = folder.path().join("built_in.rs");
    fs::copy(module(), &copy).unwrap();
    let placeholder = r#"{"file": {"addresses": ["https://placeholder.invalid/larp.zip"]}}"#;
    fs::write(folder.path().join("built-in.json"), placeholder).unwrap();
    let refused = build_module(&copy, true, &release).unwrap_err();
    let reason = "the built-in list still names placeholder files";
    assert!(refused.contains(reason), "{refused}");
    assert_eq!(build_module(&copy, true, &[]), Ok(()));
}
