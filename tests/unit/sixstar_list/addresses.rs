//! The project's own GitHub and Codeberg addresses, and the application id.

use std::fs;
use std::path::Path;
use std::process::Command;

use super::reporting::host_bases;

const MANIFEST: &str = env!("CARGO_MANIFEST_DIR");

fn text(path: &str) -> String {
    fs::read_to_string(Path::new(MANIFEST).join(path)).expect(path)
}

fn pkgbuild_field(pkgbuild: &str, name: &str) -> String {
    let prefix = format!("{name}=");
    pkgbuild
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("{name} in PKGBUILD"))
        .trim_matches('\'')
        .to_owned()
}

fn old_github_addresses(bytes: &[u8]) -> Vec<String> {
    let owner = "uwuclxdy";
    [
        format!("github.com/{owner}"),
        format!("githubusercontent.com/{owner}"),
    ]
    .into_iter()
    .filter(|needle| {
        bytes
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
    })
    .collect()
}

#[test]
fn the_tracked_tree_has_no_old_github_address() {
    let owner = "uwuclxdy";
    assert_eq!(
        old_github_addresses(format!("https://github.com/{owner}/sixstar").as_bytes()),
        [format!("github.com/{owner}")]
    );
    assert_eq!(
        old_github_addresses(
            format!("https://raw.githubusercontent.com/{owner}/sixstar/list/").as_bytes()
        ),
        [format!("githubusercontent.com/{owner}")]
    );
    assert_eq!(
        old_github_addresses(format!("https://codeberg.org/{owner}/sixstar").as_bytes()),
        Vec::<String>::new()
    );

    let root = Path::new(MANIFEST);
    let listed = Command::new("git")
        .args(["-C", MANIFEST, "ls-files", "-z"])
        .output()
        .expect("run git ls-files");
    assert!(listed.status.success(), "git ls-files: {listed:?}");
    let mut hits = Vec::new();
    for path in listed
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
    {
        let path = String::from_utf8(path.to_vec()).expect("a UTF-8 path");
        let bytes = fs::read(root.join(&path)).unwrap_or_else(|error| panic!("{path}: {error}"));
        for needle in old_github_addresses(&bytes) {
            hits.push(format!("{path} has {needle}"));
        }
    }
    assert!(hits.is_empty(), "old GitHub addresses remain: {hits:?}");
}

#[test]
fn the_hosts_keep_their_order_and_codeberg_and_the_app_id_stay() {
    assert_eq!(
        host_bases(),
        [
            "https://raw.githubusercontent.com/cld0x67/sixstar/list/",
            "https://codeberg.org/uwuclxdy/sixstar/raw/branch/list/",
        ]
    );
    for (path, line) in [
        (
            "src/ui.rs",
            r#"const APP_ID: &str = "io.github.uwuclxdy.sixstar";"#,
        ),
        (
            "src/engine/audio/desktop.rs",
            r#"const APPLICATION_ID: &CStr = c"io.github.uwuclxdy.sixstar";"#,
        ),
        (
            "src/engine/sandbox/connection.rs",
            r#"const NAME: &str = "io.github.uwuclxdy.sixstar";"#,
        ),
        (
            "tests/package.rs",
            r#"const APP_ID: &str = "io.github.uwuclxdy.sixstar";"#,
        ),
    ] {
        assert!(text(path).contains(line), "{path} no longer holds {line}");
    }
}

#[test]
fn the_aur_packages_name_cld0x67_and_each_srcinfo_matches_its_pkgbuild() {
    let new_url = "https://github.com/cld0x67/sixstar";

    let source = text("packaging/aur/sixstar/PKGBUILD");
    let source_info = text("packaging/aur/sixstar/.SRCINFO");
    let url = pkgbuild_field(&source, "url");
    let version = pkgbuild_field(&source, "pkgver");
    assert_eq!(url, new_url);
    assert!(
        source.contains(r#"source=("git+$url.git#tag=v$pkgver")"#),
        "{source}"
    );
    assert!(
        source_info
            .lines()
            .any(|line| line == format!("\turl = {url}")),
        "{source_info}"
    );
    assert!(
        source_info
            .lines()
            .any(|line| line == format!("\tsource = git+{url}.git#tag=v{version}")),
        "{source_info}"
    );

    let binary = text("packaging/aur/sixstar-bin/PKGBUILD");
    let binary_info = text("packaging/aur/sixstar-bin/.SRCINFO");
    let url = pkgbuild_field(&binary, "url");
    let version = pkgbuild_field(&binary, "pkgver");
    let name = pkgbuild_field(&binary, "_name");
    assert_eq!(url, new_url);
    assert!(
        binary.contains(
            r#"source_x86_64=("$url/releases/download/v$pkgver/$_name-$pkgver-x86_64.tar.gz")"#
        ),
        "{binary}"
    );
    assert!(
        binary_info
            .lines()
            .any(|line| line == format!("\turl = {url}")),
        "{binary_info}"
    );
    assert!(
        binary_info.lines().any(|line| line
            == format!(
                "\tsource_x86_64 = {url}/releases/download/v{version}/{name}-{version}-x86_64.tar.gz"
            )),
        "{binary_info}"
    );
}
