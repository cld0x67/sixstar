//! The larp from a repository the person names: the build its link gives, its file for this
//! system and card maker, installing and keeping it beside the official larp and another link's
//! larp, what the repository offers when its file changes, and the one choice a start asks.

use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::net::TcpStream;

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use super::tests::{Answer, Forge};
use super::*;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::list::Lists;
use crate::engine::list::{CardMaker, System};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::state::{Folders, Section, State};
use crate::engine::test_server::{Request, Server, head};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::update::Updates;

/// A well-formed public key for lists the tests read as the built-in one.
#[cfg(any(target_os = "linux", windows))]
const KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
const GITHUB: &str = "https://github.com/maker/larp";
const FORGE: &str = "https://forge.example/maker/larp";
const DATE: &str = "2026-12-13T03:38:44Z";

/// The maker folder of a source key: sixteen digits on Windows, all sixty-four elsewhere.
fn maker_folder(key: &str) -> String {
    let digits = if cfg!(windows) { 16 } else { 64 };
    format!("maker-{}", &key[..digits])
}

#[cfg(any(target_os = "linux", windows))]
fn built_in(folder: &Path) -> Updates {
    fs::create_dir_all(folder).expect("the updates folder");
    let list: Value = serde_json::from_str(include_str!("../../src/engine/list/built-in.json"))
        .expect("the built-in list");
    let lists = Lists::open_from(folder, KEY, &list.to_string()).expect("the list");
    Updates::start(lists, folder, None, false, |_| {}).expect("the update thread")
}

fn sha256(bytes: &[u8]) -> Sha256 {
    let sum = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    let mut out = [0; 32];
    out.copy_from_slice(sum.as_ref());
    out.into()
}

fn digest_of(bytes: &[u8]) -> String {
    format!("sha256:{}", sha256(bytes))
}

/// A larp package of the test's own: `bin/larp.exe` at its top.
fn larp_zip(payload: &[u8]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().unix_permissions(0o644);
    archive
        .start_file("bin/larp.exe", options)
        .expect("pack the executable");
    archive.write_all(payload).expect("write the executable");
    archive.finish().expect("end the archive").into_inner()
}

/// The release list path a larp build's lookup asks, as the test's door shows it.
fn larp_releases_path(repository: &str) -> String {
    let (host, rest) = repository
        .strip_prefix("https://")
        .expect("an https repository")
        .split_once('/')
        .expect("owner and name");
    if host == "github.com" {
        format!("/api.github.com/repos/{rest}/releases?per_page=30")
    } else {
        format!("/{host}/api/v1/repos/{rest}/releases?limit=30")
    }
}

/// One release of the test's own, at the GitHub or Forgejo shape a lookup reads.
fn release_of(tag: &str, prerelease: bool, published: &str, assets: &[Value]) -> Value {
    json!({
        "id": 1,
        "tag_name": tag,
        "name": format!("larp {tag}"),
        "draft": false,
        "prerelease": prerelease,
        "published_at": published,
        "assets": assets,
    })
}

/// One asset served at `/files/<name>` by `forge`.
fn served(
    forge: &Forge,
    name: &str,
    bytes: &[u8],
    id: u64,
    digest: Option<&str>,
    time: &str,
) -> Value {
    forge.put(&format!("/files/{name}"), Answer::File(bytes.to_vec()));
    let mut asset = json!({
        "id": id,
        "name": name,
        "size": bytes.len() as u64,
        "browser_download_url": forge.address(&format!("/files/{name}")),
        "download_count": 3,
        "updated_at": time,
        "created_at": time,
    });
    if let Some(digest) = digest {
        asset["digest"] = json!(digest);
    }
    asset
}

/// An asset at an HTTPS address of the launcher's shape that the test never downloads.
fn unserved(name: &str, size: u64) -> Value {
    json!({
        "id": 7,
        "name": name,
        "size": size,
        "browser_download_url": format!("https://files.example/{name}"),
    })
}

/// The files of a folder with their bytes, and each folder, so that any change shows.
fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(folder: &Path, found: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).expect("an entry");
            if meta.is_dir() {
                found.insert(path.clone(), Vec::new());
                walk(&path, found);
            } else {
                found.insert(path.clone(), fs::read(&path).unwrap_or_default());
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, &mut found);
    found
}

/// A graphics card of the test's own, of the maker NVIDIA.
#[cfg(any(target_os = "linux", windows))]
fn nvidia_card() -> Card {
    Card {
        name: "A card".to_owned(),
        maker: crate::engine::hardware::Maker::Nvidia,
        kind: crate::engine::hardware::Kind::Own,
        video_memory: 16 << 30,
        driver: crate::engine::hardware::Driver {
            id: crate::engine::hardware::DriverId::Other,
            name: "a driver".to_owned(),
            version: "1".to_owned(),
            number: [1, 0, 0],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: None,
    }
}

/// A judged data folder of the test's own.
#[cfg(any(target_os = "linux", windows))]
fn claimed(root: &Path) -> DataFolder {
    let game = root.join("game-folder");
    fs::create_dir_all(&game).expect("the game folder");
    fs::write(game.join("game.exe"), b"MZ").expect("the game exe");
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("data"),
    })
    .expect("the state");
    state.settings_mut().game_folder = Some(game.clone());
    state.settings_mut().game_exe = Some(game.join("game.exe"));
    state.judge().expect("the data folder")
}

/// Installs the release `tag` of `build` from `forge` through the lookup and install a person's
/// larp takes, and gives the version installed and the update it came from.
fn install(
    data: &Path,
    forge: &Forge,
    build: &Build,
    maker: Option<CardMaker>,
) -> (Update, Installed) {
    fs::create_dir_all(data).expect("the data folder");
    let update = larp_update_with(
        &forge.pace(),
        data,
        build,
        System::Linux,
        maker,
        &Cancel::default(),
    )
    .expect("the lookup")
    .expect("an offer");
    let installed = install_update_with(
        &forge.conduct(),
        data,
        build,
        &update,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the install");
    (update, installed)
}

#[test]
fn a_repository_link_makes_one_larp_build_and_other_links_are_refused() {
    let build = larp_build(FORGE).expect("a repository link");
    assert_eq!(build.id, "larp");
    assert_eq!(build.name, "larp");
    assert_eq!(build.repository, FORGE);
    assert_eq!(build.executable, "bin/larp.exe");
    assert_eq!(build.tag_prefix, None);
    assert_eq!(build.archive_name, None);
    assert_eq!(build.archive_parts, None);
    assert_eq!(build.systems, [THIS_SYSTEM]);
    assert_eq!(build.makers, Vec::<CardMaker>::new());
    assert_eq!(build.not_makers, Vec::<CardMaker>::new());
    for spelled in [
        "https://forge.example/maker/larp/",
        "https://forge.example/maker/larp.git",
        "https://FORGE.example/maker/larp",
        "https://forge.example/maker/larp.git/",
    ] {
        let other = larp_build(spelled).unwrap_or_else(|error| panic!("{spelled}: {error}"));
        assert_eq!(other.repository, FORGE, "{spelled}");
        assert_eq!(Source::of(&other), Source::of(&build), "{spelled}");
    }
    // Another repository is another source, with its own key.
    let other = larp_build("https://forge.example/maker/other").expect("another repository");
    assert_ne!(Source::of(&other).key(), Source::of(&build).key());
    let shared_benchmark = larp_build("https://198.18.0.1/maker/larp")
        .expect("198.18.0.0/15 stays public for proxies");
    assert_eq!(shared_benchmark.repository, "https://198.18.0.1/maker/larp");

    for refused in [
        "http://forge.example/maker/larp",
        "https://forge.example/maker/larp/releases",
        "https://forge.example/maker",
        "https://forge.example/maker/larp/extra",
        "https://user@forge.example/maker/larp",
        "https://forge.example:8443/maker/larp",
        "https://forge.example/maker/larp?tab=releases",
        "https://forge.example/maker/larp#releases",
        "https://localhost/maker/larp",
        "https://127.0.0.1/maker/larp",
        "https://127.1/maker/larp",
        "https://2130706433/maker/larp",
        "https://0x7f000001/maker/larp",
        "https://10.0.0.5/maker/larp",
        "https://100.64.0.1/maker/larp",
        "https://100.127.255.255/maker/larp",
        "https://172.16.0.1/maker/larp",
        "https://192.168.1.1/maker/larp",
        "https://169.254.169.254/maker/larp",
        "https://0.0.0.0/maker/larp",
        "not a repository",
        "",
    ] {
        let error = larp_build(refused).expect_err("not a repository link");
        assert!(
            matches!(&error, LookupError::Repository { .. }),
            "{refused}: {error:?}"
        );
    }
}

/// The eight files larp's releases carry, as the lookup reads them.
fn larp_assets(forge: &Forge, zip: &[u8]) -> Vec<Value> {
    let full = [
        "larp-v1.3.1-linux-linux-FULL.zip",
        "larp-v1.3.1-windows-FULL.zip",
        "larp-v1.3.1-amd-windows-amd-FULL.zip",
        "larp-v1.3.1-arc-windows-arc-FULL.zip",
    ];
    let mut assets: Vec<Value> = full
        .iter()
        .map(|name| served(forge, name, zip, 7, None, DATE))
        .collect();
    for name in [
        "larp-v1.3.1-linux-linux-UPDATE.zip",
        "larp-v1.3.1-windows-UPDATE.zip",
        "larp-v1.3.1-macos-FULL.zip",
        "SHA256SUMS.txt",
    ] {
        assets.push(served(forge, name, b"not the larp", 8, None, DATE));
    }
    assets
}

#[test]
fn the_persons_larp_file_is_the_one_for_this_system_and_card_maker() {
    let zip = larp_zip(b"the fork");
    let forge = Forge::start();
    forge.put(
        &larp_releases_path(GITHUB),
        Answer::Body(
            json!([release_of(
                "v1.3.1",
                false,
                DATE,
                &larp_assets(&forge, &zip)
            )])
            .to_string(),
        ),
    );
    let build = larp_build(GITHUB).expect("a GitHub repository link");
    let data = tempfile::tempdir().expect("a test folder");
    let look = |system: System, maker: Option<CardMaker>| {
        larp_update_with(
            &forge.pace(),
            data.path(),
            &build,
            system,
            maker,
            &Cancel::default(),
        )
    };
    let chosen = |system: System, maker: Option<CardMaker>, asset: &str| {
        let update = look(system, maker)
            .unwrap_or_else(|error| panic!("{system:?} {maker:?}: {error}"))
            .unwrap_or_else(|| panic!("{system:?} {maker:?}: no offer"));
        assert_eq!(
            (update.to.as_str(), update.asset.as_str(), update.size),
            ("v1.3.1", asset, zip.len() as u64),
            "{system:?} {maker:?}"
        );
        assert_eq!(update.from, None);
        assert!(!update.changed);
    };
    chosen(System::Linux, None, "larp-v1.3.1-linux-linux-FULL.zip");
    for maker in [
        Some(CardMaker::Amd),
        Some(CardMaker::Nvidia),
        Some(CardMaker::Intel),
        Some(CardMaker::Apple),
    ] {
        chosen(System::Linux, maker, "larp-v1.3.1-linux-linux-FULL.zip");
    }
    chosen(
        System::Windows,
        Some(CardMaker::Nvidia),
        "larp-v1.3.1-windows-FULL.zip",
    );
    chosen(
        System::Windows,
        Some(CardMaker::Amd),
        "larp-v1.3.1-amd-windows-amd-FULL.zip",
    );
    chosen(
        System::Windows,
        Some(CardMaker::Intel),
        "larp-v1.3.1-arc-windows-arc-FULL.zip",
    );
    for (system, maker) in [
        (System::Windows, None),
        (System::Windows, Some(CardMaker::Apple)),
        (System::MacOs, None),
    ] {
        let error = look(system, maker).expect_err("no file for this computer");
        assert!(
            matches!(&error, LookupError::NoArchive { version, .. } if version == "v1.3.1"),
            "{system:?} {maker:?}: {error:?}"
        );
    }
    // Only the release list was asked, with the GitHub API's page size: no file was downloaded.
    let asked = forge.asked();
    assert_eq!(
        asked,
        vec!["/api.github.com/repos/maker/larp/releases?per_page=30"; asked.len()]
    );

    // A Forgejo asks its own API with its own page size.
    let forge = Forge::start();
    forge.put(
        &larp_releases_path(FORGE),
        Answer::Body(
            json!([release_of(
                "v1.3.1",
                false,
                DATE,
                &larp_assets(&forge, &zip)
            )])
            .to_string(),
        ),
    );
    let build = larp_build(FORGE).expect("a forge repository link");
    let found = larp_update_with(
        &forge.pace(),
        data.path(),
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect("the lookup")
    .expect("an offer");
    assert_eq!(found.asset, "larp-v1.3.1-linux-linux-FULL.zip");
    assert_eq!(
        forge.asked(),
        ["/forge.example/api/v1/repos/maker/larp/releases?limit=30"]
    );
}

#[test]
fn a_fork_that_ships_only_windows_files_gives_its_reason_and_downloads_nothing() {
    let forge = Forge::start();
    let assets = [
        served(
            &forge,
            "larp-v1.3.1-windows-FULL.zip",
            b"windows",
            7,
            None,
            DATE,
        ),
        served(
            &forge,
            "larp-v1.3.1-amd-windows-amd-FULL.zip",
            b"amd",
            8,
            None,
            DATE,
        ),
    ];
    forge.put(
        &larp_releases_path(FORGE),
        Answer::Body(json!([release_of("v1.3.1", false, DATE, &assets)]).to_string()),
    );
    let build = larp_build(FORGE).expect("a forge repository link");
    let data = tempfile::tempdir().expect("a test folder");
    let error = larp_update_with(
        &forge.pace(),
        data.path(),
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect_err("no Linux file");
    assert!(
        matches!(&error, LookupError::NoArchive { version, .. } if version == "v1.3.1"),
        "{error:?}"
    );
    assert_eq!(
        forge.asked(),
        ["/forge.example/api/v1/repos/maker/larp/releases?limit=30"]
    );
}

#[test]
fn the_lookup_takes_the_newest_stable_file_and_each_bad_release_has_its_reason() {
    let zip = larp_zip(b"stable");
    let data = tempfile::tempdir().expect("a test folder");
    let build = build_larp(FORGE);
    // A newer test release is passed over, and a draft is not a release at all.
    let mut draft = release_of(
        "v1.5.0",
        false,
        "2026-12-16T00:00:00Z",
        &[unserved(
            "larp-v1.5.0-linux-linux-FULL.zip",
            zip.len() as u64,
        )],
    );
    draft["draft"] = json!(true);
    let list = json!([
        draft,
        release_of(
            "v1.4.0-pre.1",
            true,
            "2026-12-15T21:37:43Z",
            &[unserved(
                "larp-v1.4.0-linux-linux-FULL.zip",
                zip.len() as u64
            )]
        ),
        release_of(
            "v1.3.1",
            false,
            DATE,
            &[unserved(
                "larp-v1.3.1-linux-linux-FULL.zip",
                zip.len() as u64
            )]
        ),
        release_of(
            "v1.2.0",
            false,
            "2026-12-11T19:04:15Z",
            &[unserved(
                "larp-v1.2.0-linux-linux-FULL.zip",
                zip.len() as u64
            )]
        ),
    ]);
    let forge = Forge::start();
    forge.put(&larp_releases_path(FORGE), Answer::Body(list.to_string()));
    let found = larp_update_with(
        &forge.pace(),
        data.path(),
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect("the lookup")
    .expect("an offer");
    assert_eq!(found.to, "v1.3.1");

    let refused = |list: Value| {
        let forge = Forge::start();
        forge.put(&larp_releases_path(FORGE), Answer::Body(list.to_string()));
        let data = tempfile::tempdir().expect("a test folder");
        let build = build_larp(FORGE);
        let error = larp_update_with(
            &forge.pace(),
            data.path(),
            &build,
            System::Linux,
            None,
            &Cancel::default(),
        )
        .expect_err("a refused release");
        assert!(
            forge
                .asked()
                .iter()
                .all(|path| path == &larp_releases_path(FORGE)),
            "{:?}",
            forge.asked()
        );
        error
    };
    let full = || [unserved("larp-v1.3.1-linux-linux-FULL.zip", 9)];
    for (what, list, check) in [
        (
            "no stable release",
            json!([release_of("v1.3.1-rc.1", true, DATE, &full())]),
            "no release",
        ),
        ("an empty list", json!([]), "no release"),
        (
            "a tag that leads elsewhere",
            json!([release_of("../v1.3.1", false, DATE, &full())]),
            "folder name",
        ),
        (
            "no file for Linux",
            json!([release_of(
                "v1.3.1",
                false,
                DATE,
                &[unserved("larp-v1.3.1-windows-FULL.zip", 9)]
            )]),
            "has no archive",
        ),
        (
            "two files for Linux",
            json!([release_of(
                "v1.3.1",
                false,
                DATE,
                &[
                    unserved("larp-v1.3.1-linux-linux-FULL.zip", 9),
                    unserved("larp-v1.3.2-linux-linux-FULL.zip", 9),
                ]
            )]),
            "more than one archive",
        ),
        (
            "a file over 10 GB",
            json!([release_of(
                "v1.3.1",
                false,
                DATE,
                &[unserved("larp-v1.3.1-linux-linux-FULL.zip", 10_000_000_001)]
            )]),
            "10000000001 bytes",
        ),
        (
            "a file of no bytes",
            json!([release_of(
                "v1.3.1",
                false,
                DATE,
                &[unserved("larp-v1.3.1-linux-linux-FULL.zip", 0)]
            )]),
            "0 bytes",
        ),
    ] {
        let error = refused(list);
        assert!(error.to_string().contains(check), "{what}: {error}");
    }

    // A download address the launcher does not take is refused, and no file is asked for.
    for address in [
        "http://files.example/larp.zip",
        "https://user@files.example/larp.zip",
        "https://files.example:8443/larp.zip",
        "ftp://files.example/larp.zip",
        "https://localhost/larp.zip",
        "https://127.0.0.1/larp.zip",
        "https://127.1/larp.zip",
        "https://2130706433/larp.zip",
        "https://10.0.0.5/larp.zip",
        "https://100.64.0.1/larp.zip",
        "https://192.168.1.1/larp.zip",
        "https://169.254.169.254/larp.zip",
        "https://0.0.0.0/larp.zip",
        "not an address",
    ] {
        let forge = Forge::start();
        let mut asset = unserved("larp-v1.3.1-linux-linux-FULL.zip", 9);
        asset["browser_download_url"] = json!(address);
        forge.put(
            &larp_releases_path(FORGE),
            Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
        );
        let data = tempfile::tempdir().expect("a test folder");
        let build = build_larp(FORGE);
        let error = larp_update_with(
            &forge.pace(),
            data.path(),
            &build,
            System::Linux,
            None,
            &Cancel::default(),
        )
        .expect_err("a bad address");
        assert!(
            matches!(&error, LookupError::Unreadable { refused: true, .. }),
            "{address}: {error:?}"
        );
        assert_eq!(forge.asked(), [larp_releases_path(FORGE)], "{address}");
    }

    // A host that answers nothing usable gives its own reason.
    let forge = Forge::start();
    forge.put(&larp_releases_path(FORGE), Answer::Status(404));
    let data = tempfile::tempdir().expect("a test folder");
    let build = build_larp(FORGE);
    let error = larp_update_with(
        &forge.pace(),
        data.path(),
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect_err("a missing repository");
    assert!(
        matches!(&error, LookupError::Status { status: 404, .. }),
        "{error:?}"
    );
    forge.put(
        &larp_releases_path(FORGE),
        Answer::Body("<html>gone</html>".to_owned()),
    );
    let error = larp_update_with(
        &forge.pace(),
        data.path(),
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect_err("rubbish");
    assert!(
        matches!(&error, LookupError::Unreadable { refused: false, .. }),
        "{error:?}"
    );

    // No network: the reason names the address, and nothing was downloaded.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let gone = closed.local_addr().expect("the local address");
    drop(closed);
    let unreachable = Pace {
        door: Some(gone),
        ..forge.pace()
    };
    let error = larp_update_with(
        &unreachable,
        data.path(),
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect_err("no connection");
    assert!(
        matches!(&error, LookupError::NoConnection { .. }),
        "{error:?}"
    );
}

#[test]
fn a_larp_release_behind_a_full_page_of_test_releases_is_found() {
    let forge = Forge::start();
    let tests: Vec<Value> = (0..30)
        .map(|index| {
            release_of(
                &format!("v1.4.0-rc.{index}"),
                true,
                &format!("2027-01-{:02}T00:00:00Z", index + 1),
                &[],
            )
        })
        .collect();
    forge.put(
        &larp_releases_path(FORGE),
        Answer::Body(Value::Array(tests).to_string()),
    );
    let stable = json!([release_of(
        "v1.3.1",
        false,
        DATE,
        &[unserved("larp-v1.3.1-linux-linux-FULL.zip", 9)]
    )]);
    forge.put(
        &format!("{}&page=2", larp_releases_path(FORGE)),
        Answer::Body(stable.to_string()),
    );
    let data = tempfile::tempdir().expect("a test folder");
    let build = build_larp(FORGE);
    let found = larp_update_with(
        &forge.pace(),
        data.path(),
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect("the lookup")
    .expect("an offer");
    assert_eq!(found.to, "v1.3.1");
    assert_eq!(
        forge.asked(),
        [
            larp_releases_path(FORGE),
            format!("{}&page=2", larp_releases_path(FORGE)),
        ]
    );
}

/// The lookup of the link's larp goes through a proxy named by its local name, as the signed
/// list's does.
#[test]
fn the_links_lookup_goes_through_a_proxy_named_locally() {
    use crate::engine::fetch::Proxy;

    let zip = larp_zip(b"the fork");
    let forge = Forge::start();
    let assets = larp_assets(&forge, &zip);
    let body = json!([release_of("v1.3.1", false, DATE, &assets)]).to_string();
    let proxy = Server::start(move |_, _, stream| {
        head(
            stream,
            "200 OK",
            &format!("Content-Length: {}\r\n", body.len()),
        )?;
        stream.write_all(body.as_bytes())
    });
    let data = tempfile::tempdir().expect("a test folder");
    let build = build_larp(FORGE);
    let pace = Pace {
        proxy: Some(Proxy::by_hand(
            &format!("http://localhost:{}", proxy.door.port()),
            None,
        )),
        ..forge.pace()
    };
    let update = larp_update_with(
        &pace,
        data.path(),
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect("the lookup through the proxy")
    .expect("an offer");
    assert_eq!(update.to, "v1.3.1");
    assert_eq!(update.asset, "larp-v1.3.1-linux-linux-FULL.zip");
    let asked = proxy.requests();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        asked[0].all.starts_with("GET http://"),
        "{:?}",
        asked[0].all
    );
    assert!(
        forge.asked().is_empty(),
        "the stand-in repository was not asked"
    );
}

/// Behind a proxy the link's host is judged before the request: a local name is refused, the
/// proxy is not asked, and a name this computer cannot resolve goes on to the proxy.
#[test]
fn the_links_lookup_behind_a_proxy_judges_its_host_before_the_request() {
    use crate::engine::fetch::Proxy;

    let forge = Forge::start();
    let proxy =
        Server::start(|_, _, stream| head(stream, "502 Bad Gateway", "Content-Length: 0\r\n"));
    let data = tempfile::tempdir().expect("a test folder");
    let unreachable = Pace {
        door: None,
        proxy: Some(Proxy::by_hand(
            &format!("http://127.0.0.1:{}", proxy.door.port()),
            None,
        )),
        ..forge.pace()
    };
    let mut local = build_larp(FORGE);
    local.repository = "https://localhost/maker/larp".to_owned();
    let refused = larp_update_with(
        &unreachable,
        data.path(),
        &local,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect_err("a local host");
    assert!(
        matches!(refused, LookupError::Repository { .. }),
        "{refused:?}"
    );
    assert!(proxy.requests().is_empty(), "no request went to the proxy");

    let unknown = build_larp("https://forge.invalid/maker/larp");
    let error = larp_update_with(
        &unreachable,
        data.path(),
        &unknown,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect_err("the proxy answers nothing");
    assert!(
        !matches!(error, LookupError::Repository { .. }),
        "{error:?}"
    );
    let asked = proxy.requests();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        asked[0].all.starts_with("CONNECT forge.invalid:443 "),
        "{:?}",
        asked[0].all
    );
}

/// The release lookup's own reason for a failed request: a host the resolver refused as private
/// is its own kind, never a network that is down.
#[test]
fn a_request_refused_as_private_is_not_a_network_that_is_down() {
    let address = "https://internal.example/api/v1/repos/maker/larp/releases?limit=30";
    let refused = release::connection_error(
        address,
        format!(
            "error sending request for url ({address}): client error (Connect): dns error: failed \
             to lookup address information: the host names {}",
            crate::engine::fetch::PRIVATE_NETWORK
        ),
    );
    assert!(
        matches!(refused, LookupError::PrivateNetwork { .. }),
        "{refused:?}"
    );
    let down = release::connection_error(
        address,
        "error sending request for url: client error (Connect): dns error: failed to lookup \
         address information: Name or service not known"
            .to_owned(),
    );
    assert!(matches!(down, LookupError::NoConnection { .. }), "{down:?}");
}

/// The build for `link`, which names a repository.
fn build_larp(link: &str) -> Build {
    larp_build(link).expect("a repository link")
}

#[test]
fn the_lookup_sends_only_the_fixed_program_name() {
    let list = json!([release_of(
        "v1.3.1",
        false,
        DATE,
        &[unserved("larp-v1.3.1-linux-linux-FULL.zip", 9)]
    )]);
    let body = list.to_string();
    let server = Server::start(move |_, _: &Request, stream: &mut TcpStream| {
        head(
            stream,
            "200 OK",
            &format!("Content-Length: {}\r\n", body.len()),
        )?;
        stream.write_all(body.as_bytes())
    });
    let pace = Pace {
        door: Some(server.door),
        ..Pace::RELEASED
    };
    let data = tempfile::tempdir().expect("a test folder");
    let build = build_larp(FORGE);
    larp_update_with(
        &pace,
        data.path(),
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect("the lookup")
    .expect("an offer");
    let requests = server.requests();
    let [request] = requests.as_slice() else {
        panic!("one request: {requests:?}");
    };
    let headers: Vec<String> = request
        .all
        .lines()
        .skip(1)
        .map(str::to_ascii_lowercase)
        .collect();
    assert!(
        headers.iter().any(|line| line == "user-agent: sixstar"),
        "{:?}",
        request.all
    );
    assert!(
        headers
            .iter()
            .all(|line| !line.starts_with("authorization") && !line.starts_with("cookie")),
        "{:?}",
        request.all
    );
    assert!(
        !request.all.to_lowercase().contains("token"),
        "{:?}",
        request.all
    );
}

#[test]
fn the_linked_larp_is_installed_beside_the_official_one_and_checks_the_announced_digest() {
    let dir = tempfile::tempdir().expect("a test folder");
    let data = dir.path().join("data");
    let config = dir.path().join("config");
    // The official larp, complete and recorded, and the versions record beside the settings.
    let official = data.join("tools/larp/v1.3.1");
    fs::create_dir_all(official.join("files/bin")).expect("official larp files");
    fs::write(official.join("files/bin/larp.exe"), b"official").expect("official larp");
    let official_sha = sha256(b"official");
    fs::write(
        official.join("record.json"),
        json!({"sha256": official_sha.to_string(), "kind": "Zip", "entries": []}).to_string(),
    )
    .expect("the official record");
    fs::create_dir_all(&config).expect("the config folder");
    fs::write(config.join("updates.json"), r#"{"checked_at":null}"#).expect("the versions");
    let before = tree(&data.join("tools/larp"));
    let versions_before = fs::read(config.join("updates.json")).expect("the versions record");

    let archive = larp_zip(b"the fork");
    let forge = Forge::start();
    let name = "larp-v1.3.1-linux-linux-FULL.zip";
    let asset = served(&forge, name, &archive, 7, Some(&digest_of(&archive)), DATE);
    forge.put(
        &larp_releases_path(GITHUB),
        Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
    );
    let build = build_larp(GITHUB);
    let (update, found) = install(&data, &forge, &build, None);
    let key = Source::of(&build).key();
    assert_eq!(update.from, None);
    assert_eq!(update.to, "v1.3.1");
    assert_eq!(update.asset, name);
    assert_eq!(update.size, archive.len() as u64);
    assert!(!update.changed);
    assert_eq!(
        found,
        Installed {
            source: key,
            sha256: sha256(&archive),
            id: "larp".to_owned(),
            version: "v1.3.1".to_owned(),
            published: 1_797_133_124,
            fraction: String::new(),
            root: data
                .join("tools")
                .join(maker_folder(&key.to_string()))
                .join("v1.3.1/files"),
            executable: PathBuf::from("bin/larp.exe"),
            damaged: false,
        }
    );
    assert_eq!(installed(&data, &build), Some(found.clone()));
    assert_eq!(
        fs::read(found.root.join("bin/larp.exe")).expect("the fork's program"),
        b"the fork"
    );
    // The record is the build's own: the official larp's files and versions record are untouched.
    assert_eq!(tree(&data.join("tools/larp")), before);
    assert_eq!(
        fs::read(config.join("updates.json")).expect("the versions record"),
        versions_before
    );
    assert!(!data.join("tools/larp/.installed.json").exists());
    // The same release with the same bytes is not offered again.
    assert_eq!(
        larp_update_with(
            &forge.pace(),
            &data,
            &build,
            System::Linux,
            None,
            &Cancel::default()
        )
        .expect("the lookup"),
        None
    );

    // Bytes that do not match the announced digest are refused and leave nothing installed.
    let fresh = dir.path().join("digest");
    fs::create_dir_all(&fresh).expect("the data folder");
    let forge = Forge::start();
    let mut wrong = served(&forge, name, &archive, 7, None, DATE);
    wrong["digest"] = json!(digest_of(b"another file"));
    forge.put(
        &larp_releases_path(GITHUB),
        Answer::Body(json!([release_of("v1.3.1", false, DATE, &[wrong])]).to_string()),
    );
    let update = larp_update_with(
        &forge.pace(),
        &fresh,
        &build,
        System::Linux,
        None,
        &Cancel::default(),
    )
    .expect("the lookup")
    .expect("an offer");
    let refused = install_update_with(
        &forge.conduct(),
        &fresh,
        &build,
        &update,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect_err("the digest differs");
    let InstallError::Fetch { source, .. } = &refused else {
        panic!("{refused:?}");
    };
    assert!(
        matches!(
            source.as_ref(),
            FetchError::WrongSha256 { expected, found, .. }
                if *expected == sha256(b"another file") && *found == sha256(&archive)
        ),
        "{source:?}"
    );
    assert_eq!(installed(&fresh, &build), None);
    assert!(
        !fresh
            .join("tools")
            .join(maker_folder(&key.to_string()))
            .join("v1.3.1")
            .exists(),
        "the refused bytes stayed on disk"
    );
}

#[test]
fn other_bytes_under_the_same_tag_are_offered_and_the_old_larp_keeps_starting() {
    let dir = tempfile::tempdir().expect("a test folder");
    let data = dir.path().join("data");
    let build = build_larp(FORGE);
    let key = Source::of(&build).key();
    let first = larp_zip(b"first");
    let second = larp_zip(b"second, a little longer");
    let name = "larp-v1.3.1-linux-linux-FULL.zip";
    let forge = Forge::start();
    let asset = served(&forge, name, &first, 7, Some(&digest_of(&first)), DATE);
    forge.put(
        &larp_releases_path(FORGE),
        Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
    );
    let (_update, installed_a) = install(&data, &forge, &build, None);
    let look = |forge: &Forge| {
        larp_update_with(
            &forge.pace(),
            &data,
            &build,
            System::Linux,
            None,
            &Cancel::default(),
        )
    };
    assert_eq!(look(&forge).expect("the lookup"), None);

    // A different id, size, digest or time under the same tag is a change.
    for (what, change) in [
        ("another asset id", 8),
        ("another time", 8),
        ("other bytes", 8),
    ] {
        let forge = Forge::start();
        let archive = if what == "other bytes" {
            &second
        } else {
            &first
        };
        let mut asset = served(&forge, name, archive, 7, Some(&digest_of(archive)), DATE);
        match what {
            "another asset id" => asset["id"] = json!(change),
            "another time" => asset["updated_at"] = json!("2026-12-14T00:00:00Z"),
            _ => {}
        }
        forge.put(
            &larp_releases_path(FORGE),
            Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
        );
        let update = look(&forge)
            .unwrap_or_else(|error| panic!("{what}: {error}"))
            .unwrap_or_else(|| panic!("{what}: not offered"));
        assert_eq!(update.from.as_deref(), Some("v1.3.1"), "{what}");
        assert_eq!(update.to, "v1.3.1", "{what}");
        assert!(update.changed, "{what}");
        assert_eq!(update.size, archive.len() as u64, "{what}");
        // Until the person says yes, the old larp is what starts.
        assert_eq!(
            installed(&data, &build),
            Some(installed_a.clone()),
            "{what}"
        );
    }

    // After accepting the new bytes, the installed version is the new file and only it.
    let forge = Forge::start();
    let asset = served(&forge, name, &second, 7, Some(&digest_of(&second)), DATE);
    forge.put(
        &larp_releases_path(FORGE),
        Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
    );
    let changed = look(&forge).expect("the lookup").expect("the change");
    assert!(changed.changed);
    let installed_b = install_update_with(
        &forge.conduct(),
        &data,
        &build,
        &changed,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install the changed file");
    assert_eq!(installed_b.version, "v1.3.1");
    assert_eq!(installed_b.sha256, sha256(&second));
    assert_eq!(installed(&data, &build), Some(installed_b));
    assert_eq!(look(&forge).expect("the lookup"), None);
    assert!(
        data.join("tools")
            .join(maker_folder(&key.to_string()))
            .join(".next@v1.3.1")
            .exists()
            && !data
                .join("tools")
                .join(maker_folder(&key.to_string()))
                .join("v1.3.1")
                .exists()
    );

    // The same bytes announced with another time: accepting it records the new mark, and the
    // file is no longer offered.
    let forge = Forge::start();
    let mut asset = served(&forge, name, &second, 7, Some(&digest_of(&second)), DATE);
    asset["updated_at"] = json!("2026-12-14T00:00:00Z");
    forge.put(
        &larp_releases_path(FORGE),
        Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
    );
    let same = look(&forge).expect("the lookup").expect("the changed time");
    assert!(same.changed);
    let accepted = install_update_with(
        &forge.conduct(),
        &data,
        &build,
        &same,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install the same bytes again");
    assert_eq!(accepted.sha256, sha256(&second));
    assert_eq!(installed(&data, &build), Some(accepted));
    assert_eq!(look(&forge).expect("the lookup"), None);

    // Other bytes announced with a digest they do not match are refused, and the larp in use
    // stays.
    let forge = Forge::start();
    let mut wrong = served(&forge, name, &first, 7, None, "2026-12-15T00:00:00Z");
    wrong["digest"] = json!(digest_of(b"not the first bytes"));
    forge.put(
        &larp_releases_path(FORGE),
        Answer::Body(json!([release_of("v1.3.1", false, DATE, &[wrong])]).to_string()),
    );
    let mismatched = look(&forge).expect("the lookup").expect("the change");
    assert!(mismatched.changed);
    let refused = install_update_with(
        &forge.conduct(),
        &data,
        &build,
        &mismatched,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect_err("the digest differs");
    assert!(
        matches!(&refused, InstallError::Fetch { source, .. } if matches!(
            source.as_ref(),
            FetchError::WrongSha256 { .. }
        )),
        "{refused:?}"
    );
    let kept = installed(&data, &build).expect("the larp in use stays");
    assert_eq!(kept.version, "v1.3.1");
    assert_eq!(
        kept.sha256,
        sha256(&second),
        "the installed bytes are still the second's"
    );

    // A newer release is offered with its own version and size; a failed install leaves the old.
    let third = larp_zip(b"third");
    let forge = Forge::start();
    let mut asset = served(
        &forge,
        "larp-v1.4.0-linux-linux-FULL.zip",
        &third,
        9,
        None,
        "2026-12-15T00:00:00Z",
    );
    asset["digest"] = json!(digest_of(b"something else"));
    forge.put(
        &larp_releases_path(FORGE),
        Answer::Body(
            json!([release_of(
                "v1.4.0",
                false,
                "2026-12-15T00:00:00Z",
                &[asset]
            )])
            .to_string(),
        ),
    );
    let newer = look(&forge).expect("the lookup").expect("a newer release");
    assert_eq!(newer.from.as_deref(), Some("v1.3.1"));
    assert_eq!(newer.to, "v1.4.0");
    assert!(!newer.changed);
    assert_eq!(newer.size, third.len() as u64);
    let refused = install_update_with(
        &forge.conduct(),
        &data,
        &build,
        &newer,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect_err("the digest differs");
    assert!(
        matches!(&refused, InstallError::Fetch { source, .. } if matches!(
            source.as_ref(),
            FetchError::WrongSha256 { .. }
        )),
        "{refused:?}"
    );
    let kept = installed(&data, &build).expect("the old version keeps starting");
    assert_eq!(kept.version, "v1.3.1");
    assert_eq!(
        fs::read(kept.root.join("bin/larp.exe")).expect("the old bytes"),
        b"second, a little longer"
    );
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn two_links_keep_their_files_records_and_consents_apart() {
    let dir = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(dir.path());
    let data = data_folder.path().to_owned();
    let github = build_larp(GITHUB);
    let forge_build = build_larp(FORGE);
    let (key_a, key_b) = (Source::of(&github).key(), Source::of(&forge_build).key());
    assert_ne!(key_a, key_b);

    let archive_a = larp_zip(b"larp A");
    let forge_a = Forge::start();
    let asset_a = served(
        &forge_a,
        "larp-v1.3.1-linux-linux-FULL.zip",
        &archive_a,
        7,
        Some(&digest_of(&archive_a)),
        DATE,
    );
    forge_a.put(
        &larp_releases_path(GITHUB),
        Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset_a])]).to_string()),
    );
    let (_, installed_a) = install(&data, &forge_a, &github, None);

    let archive_b = larp_zip(b"larp B");
    let forge_b = Forge::start();
    let asset_b = served(
        &forge_b,
        "larp-v2.0.0-linux-linux-FULL.zip",
        &archive_b,
        9,
        Some(&digest_of(&archive_b)),
        "2026-12-14T00:00:00Z",
    );
    forge_b.put(
        &larp_releases_path(FORGE),
        Answer::Body(
            json!([release_of(
                "v2.0.0",
                false,
                "2026-12-14T00:00:00Z",
                &[asset_b]
            )])
            .to_string(),
        ),
    );
    let (_, installed_b) = install(&data, &forge_b, &forge_build, None);
    assert_ne!(installed_a.root, installed_b.root);
    assert_eq!(installed(&data, &github), Some(installed_a.clone()));
    assert_eq!(installed(&data, &forge_build), Some(installed_b.clone()));
    assert_eq!(
        fs::read(installed_a.root.join("bin/larp.exe")).expect("A's program"),
        b"larp A"
    );
    assert_eq!(
        fs::read(installed_b.root.join("bin/larp.exe")).expect("B's program"),
        b"larp B"
    );
    // Each record names its own source.
    let record_a = fs::read(
        data.join("tools")
            .join(maker_folder(&key_a.to_string()))
            .join(".installed.json"),
    )
    .expect("A's record");
    let record_b = fs::read(
        data.join("tools")
            .join(maker_folder(&key_b.to_string()))
            .join(".installed.json"),
    )
    .expect("B's record");
    assert_ne!(record_a, record_b);
    // Each link's lookup ignores the other's installation.
    assert_eq!(
        larp_update_with(
            &forge_a.pace(),
            &data,
            &github,
            System::Linux,
            None,
            &Cancel::default()
        )
        .expect("the lookup"),
        None
    );

    // Consent belongs to one source: another link is not confirmed by it.
    let mut settings = Settings::default();
    settings
        .sources
        .set_larp_repository(GITHUB)
        .expect("a repository link");
    settings.confirmed_larp = Some(Source::of(&github));
    assert!(larp_confirmed(&settings, &github));
    assert!(!larp_confirmed(&settings, &forge_build));
    settings.confirmed_larp = Some(Source::of(&forge_build));
    assert!(!larp_confirmed(&settings, &github));
    assert!(larp_confirmed(&settings, &forge_build));
    settings.sources.clear_larp_repository();
    assert!(settings.reset(Section::Sources));
    assert_eq!(settings.confirmed_larp, None);
    assert_eq!(settings.sources.larp_repository(), None);
    assert!(settings.sources.is_recommended());

    // With the link removed, Storage names both leftover installations with their size and they
    // can be removed as any build is.
    let updates_folder = dir.path().join("updates");
    let updates = built_in(&updates_folder);
    let card = nvidia_card();
    let context = crate::engine::storage::Context {
        updates: Some(&updates),
        card: Some(&card),
        settings: &settings,
    };
    let cancel = Cancel::default();
    let measured = crate::engine::storage::measure(&data, &context, &cancel, &mut |_| {})
        .expect("the measurement");
    let game = measured
        .parts
        .iter()
        .find(|size| size.part == crate::engine::storage::Part::GameData)
        .expect("game data");
    let mut named: Vec<(String, String, String)> = game
        .builds
        .iter()
        .map(|build| (build.id.clone(), build.name.clone(), build.version.clone()))
        .collect();
    named.sort();
    assert_eq!(
        named,
        [
            ("larp".to_owned(), "larp".to_owned(), "v1.3.1".to_owned()),
            ("larp".to_owned(), "larp".to_owned(), "v2.0.0".to_owned()),
        ]
    );
    assert!(
        game.builds.iter().all(|build| build.bytes > 0),
        "{:?}",
        game.builds
    );
    // Removal leaves the other link's larp in place.
    let leftovers = unlisted(&data, &[]);
    assert_eq!(leftovers.len(), 2);
    let a = leftovers
        .iter()
        .find(|leftover| leftover.installed.version == "v1.3.1")
        .expect("A's leftover");
    assert_eq!(Source::of(&a.build), Source::of(&github));
    remove_confirmed(&data_folder, &a.build, &a.installed).expect("remove A's leftover");
    assert_eq!(installed(&data, &github), None);
    assert_eq!(installed(&data, &forge_build), Some(installed_b));
    assert!(
        !data
            .join("tools")
            .join(maker_folder(&key_a.to_string()))
            .exists()
    );
    assert!(
        data.join("tools")
            .join(maker_folder(&key_b.to_string()))
            .exists()
    );
}

#[cfg(target_os = "linux")]
mod start_choice {
    use super::*;
    use crate::engine::fetch::{Conduct, Download};
    use crate::engine::hardware::Card;
    use crate::engine::setup;

    #[test]
    fn the_start_uses_the_confirmed_larp_of_the_link_or_says_the_game_is_not_set_up() {
        let dir = tempfile::tempdir().expect("a test folder");
        let data_folder = claimed(dir.path());
        let data = data_folder.path().to_owned();
        let updates = built_in(&dir.path().join("updates"));
        let card: Option<&Card> = None;
        let link = FORGE;

        // No link: the signed list's official larp, and its files are what is still to download.
        let mut settings = Settings::default();
        let official = start_files(&updates, card, &settings, &data).expect("the official files");
        assert_eq!(official.build, None);
        let official_larp_size = official.larp.size;
        assert!(official_larp_size > 0);
        // A settings file from before, without a sources section, is the same.
        let old_loaded = Settings::load(dir.path()).settings;
        let old = start_files(&updates, card, &old_loaded, &data).expect("the old settings");
        assert_eq!(old.build, None);

        // A link that names no repository is skipped without a request: the official larp starts.
        let before = tree(&data);
        let broken: Settings = serde_json::from_value(json!({
            "version": 1,
            "sources": {"larp_repository": "https://forge.example/maker/larp/releases"},
        }))
        .expect("the stored settings");
        assert_eq!(broken.sources.valid_larp_repository(), None);
        let files = start_files(&updates, card, &broken, &data).expect("the official larp");
        assert_eq!(files.build, None);
        assert_eq!(tree(&data), before);

        // A valid link whose larp is not installed refuses and writes nothing.
        settings
            .sources
            .set_larp_repository(link)
            .expect("a repository link");
        let build = build_larp(link);
        settings.confirmed_larp = Some(Source::of(&build));
        let refused = start_files(&updates, card, &settings, &data).expect_err("not installed yet");
        assert_eq!(
            refused,
            StartError::LarpNotInstalled {
                repository: FORGE.to_owned(),
            }
        );
        assert_eq!(tree(&data), before);
        assert_eq!(larp_in_use(&settings, &data), None);
        assert_eq!(
            saves_build_id(&settings, &data),
            Some("larp-64be97e313cbac9005a9b7054a6db4b1".to_owned()),
            "the saves name the link's larp before it is installed"
        );

        // Installed and confirmed, it starts in larp's place and the official larp is not downloaded.
        let archive = larp_zip(b"the fork");
        let forge = Forge::start();
        let asset = served(
            &forge,
            "larp-v1.3.1-linux-linux-FULL.zip",
            &archive,
            7,
            Some(&digest_of(&archive)),
            DATE,
        );
        forge.put(
            &larp_releases_path(link),
            Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
        );
        let (_, fork) = install(&data, &forge, &build, None);
        let files = start_files(&updates, card, &settings, &data).expect("the fork's files");
        assert_eq!(files.build, Some(fork.clone()));
        assert_eq!(
            files.build.as_ref().map(|found| found.id.as_str()),
            Some("larp")
        );
        assert_eq!(files.larp.version, official.larp.version);
        assert_eq!(
            setup::still_to_download(&data, &official) - setup::still_to_download(&data, &files),
            official_larp_size
        );
        assert_eq!(
            installed_saves_id(files.build.as_ref().expect("the fork")),
            "larp-64be97e313cbac9005a9b7054a6db4b1"
        );
        assert_eq!(
            saves_build_id(&settings, &data),
            Some("larp-64be97e313cbac9005a9b7054a6db4b1".to_owned())
        );
        assert_eq!(
            crate::engine::saves::key(Some("larp-64be97e313cbac9005a9b7054a6db4b1")),
            "build-6c6172702d3634626539376533313363626163393030356139623730353461366462346231"
        );
        assert_eq!(
            crate::engine::saves::key(official.build.as_ref().map(|found| found.id.as_str())),
            "larp"
        );
        assert_eq!(
            larp_in_use(&settings, &data).map(|(_, found)| found),
            Some(fork.clone())
        );

        // Installed but not confirmed: unchecked bytes are never started by themselves, and its
        // saves stay its own while its files lie here.
        settings.confirmed_larp = None;
        let refused = start_files(&updates, card, &settings, &data).expect_err("not confirmed");
        assert_eq!(
            refused,
            StartError::LarpNotConfirmed {
                repository: FORGE.to_owned(),
            }
        );
        assert_eq!(larp_in_use(&settings, &data), None);
        assert_eq!(
            saves_build_id(&settings, &data),
            Some("larp-64be97e313cbac9005a9b7054a6db4b1".to_owned())
        );

        // Another link is another source: it has nothing installed and asks for its own larp.
        let other = "https://forge.example/maker/other";
        settings
            .sources
            .set_larp_repository(other)
            .expect("another link");
        let other_build = build_larp(other);
        assert_eq!(
            saves_build_id(&settings, &data),
            Some(repository_larp_id(Source::of(&other_build).key()))
        );
        assert_eq!(
            repository_larp_id(Source::of(&other_build).key()),
            "larp-5599dc1d513f1a33794555857fe96111"
        );
        assert_ne!(
            repository_larp_id(Source::of(&build).key()),
            repository_larp_id(Source::of(&other_build).key())
        );
        settings.confirmed_larp = Some(Source::of(&other_build));
        let refused = start_files(&updates, card, &settings, &data).expect_err("other link empty");
        assert_eq!(
            refused,
            StartError::LarpNotInstalled {
                repository: other.to_owned(),
            }
        );

        // Back to the confirmed link, the larp still installed there is started again.
        settings
            .sources
            .set_larp_repository(&format!("{link}.git"))
            .expect("the first link again");
        settings.confirmed_larp = Some(Source::of(&build));
        let files = start_files(&updates, card, &settings, &data).expect("the first larp again");
        assert_eq!(files.build, Some(fork));
    }

    #[test]
    fn a_chosen_build_of_the_signed_list_keeps_larps_place_and_its_own_source() {
        let dir = tempfile::tempdir().expect("a test folder");
        let data_folder = claimed(dir.path());
        let data = data_folder.path().to_owned();
        let config = dir.path().join("config");
        fs::create_dir_all(&config).expect("the config folder");
        let mut list: Value =
            serde_json::from_str(include_str!("../../src/engine/list/built-in.json"))
                .expect("the built-in list");
        list["builds"] = json!([{
            "id": "fast",
            "name": "Fast",
            "line": "A build of the test's own.",
            "repository": "https://forge.example/maker/fast",
            "executable": "bin/run.exe",
            "systems": ["linux"],
        }]);
        let lists = Lists::open_from(&config, KEY, &list.to_string()).expect("the list");
        let updates =
            Updates::start(lists, &config, None, false, |_| {}).expect("the update thread");
        let listed = updates.with_lists(|lists| lists.current().builds[0].clone());
        assert!(listed.systems.contains(&System::Linux));

        // Install Fast, the build a person chose from the signed list.
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file("bin/run.exe", SimpleFileOptions::default())
            .expect("pack the executable");
        archive.write_all(b"run").expect("write the executable");
        let archive = archive.finish().expect("the archive").into_inner();
        let server = Server::of(&archive);
        let release = Release {
            version: "v1".to_owned(),
            published: 100,
            fraction: String::new(),
            asset: "fast.zip".to_owned(),
            size: archive.len() as u64,
            source: Source::of(&listed).key(),
            download: Download::Single(server.address("fast.zip")),
            sums: None,
            archive: Archive::Zip,
        };
        install_with(
            &Conduct::through(server.door),
            &data,
            &listed,
            &release,
            &Cancel::default(),
            &mut |_| {},
        )
        .expect("install Fast");
        // And the linked larp, confirmed.
        let link = FORGE;
        let build = build_larp(link);
        let fork_zip = larp_zip(b"the fork");
        let forge = Forge::start();
        let asset = served(
            &forge,
            "larp-v1.3.1-linux-linux-FULL.zip",
            &fork_zip,
            7,
            Some(&digest_of(&fork_zip)),
            DATE,
        );
        forge.put(
            &larp_releases_path(link),
            Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
        );
        let (_, installed_larp) = install(&data, &forge, &build, None);

        let mut settings = Settings::default();
        settings
            .sources
            .set_larp_repository(link)
            .expect("a repository link");
        settings.confirmed_larp = Some(Source::of(&build));
        settings.build = Some("fast".to_owned());
        settings
            .warned_sources
            .insert("fast".to_owned(), Source::of(&listed));
        let files = start_files(&updates, None, &settings, &data).expect("Fast starts");
        assert_eq!(
            files.build.as_ref().map(|found| found.id.as_str()),
            Some("fast")
        );
        assert_ne!(files.build, Some(installed_larp));
        assert_eq!(larp_in_use(&settings, &data), None);
    }

    /// A graphics card of the test's own, of the maker AMD.
    fn amd_card() -> Card {
        let mut card = nvidia_card();
        card.maker = crate::engine::hardware::Maker::Amd;
        card
    }

    /// The values SixStar gives larp for the Graphics page and question come from the larp the
    /// next start uses: the link's installed larp, not the official larp's folder.
    #[test]
    fn the_graphics_own_values_come_from_the_larp_the_start_uses() {
        use crate::engine::launch::graphics::own_defaults_of;

        let dir = tempfile::tempdir().expect("a test folder");
        let data_folder = claimed(dir.path());
        let data = data_folder.path().to_owned();
        let updates = built_in(&dir.path().join("updates"));
        let card = amd_card();
        let link = FORGE;
        let build = build_larp(link);
        let zip = larp_zip(b"the fork");
        let forge = Forge::start();
        let asset = served(
            &forge,
            "larp-v1.3.1-linux-linux-FULL.zip",
            &zip,
            7,
            Some(&digest_of(&zip)),
            DATE,
        );
        forge.put(
            &larp_releases_path(link),
            Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
        );
        let (_, installed) = install(&data, &forge, &build, None);
        let mut settings = Settings::default();
        settings
            .sources
            .set_larp_repository(link)
            .expect("a repository link");
        settings.confirm_larp(&build);

        // The link's larp has the FSR loader; the official larp's prepared folder is absent.
        let link_fsr = prepared_folder(&data.join("tools"), installed.source)
            .join(&installed.version)
            .join("bin/fsr/amd_fidelityfx_loader_dx12.dll");
        fs::create_dir_all(link_fsr.parent().expect("the fsr folder")).expect("make the folder");
        fs::write(&link_fsr, b"loader").expect("write the loader");
        assert_eq!(
            own_defaults_of(&data, Some(&card), &settings, &updates),
            [
                ("LARP_FRAME_RATE", "60"),
                ("LARP_UPSCALER", "fsr"),
                ("LARP_UPSCALER_SCALE", "balanced"),
            ]
        );

        // With the FSR loader only in the official larp's folder, the link's larp has none.
        fs::remove_file(&link_fsr).expect("remove the link's loader");
        let official = start_files(&updates, Some(&card), &Settings::default(), &data)
            .expect("the official files");
        let official_fsr = data
            .join("tools/.setup/larp")
            .join(format!(
                "{}+{}",
                official.larp.version, official.sdl3.version
            ))
            .join("bin/fsr/amd_fidelityfx_loader_dx12.dll");
        fs::create_dir_all(official_fsr.parent().expect("the fsr folder"))
            .expect("make the folder");
        fs::write(&official_fsr, b"loader").expect("write the loader");
        assert_eq!(
            own_defaults_of(&data, Some(&card), &settings, &updates),
            [("LARP_FRAME_RATE", "60")]
        );
    }

    fn fork_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().unix_permissions(0o644);
        for (name, bytes) in entries {
            archive.start_file(*name, options).expect("pack a file");
            archive.write_all(bytes).expect("write the file");
        }
        archive.finish().expect("end the archive").into_inner()
    }

    fn install_fork(data: &Path, build: &Build, entries: &[(&str, &[u8])], id: u64) -> Installed {
        let archive = fork_archive(entries);
        let forge = Forge::start();
        let asset = served(
            &forge,
            "larp-v1.3.1-linux-linux-FULL.zip",
            &archive,
            id,
            Some(&digest_of(&archive)),
            DATE,
        );
        forge.put(
            &larp_releases_path(FORGE),
            Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
        );
        install(data, &forge, build, None).1
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .expect("a folder")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .into_string()
                    .expect("a name")
            })
            .collect();
        names.sort_unstable();
        names
    }

    /// A start folder holds the links the release in use makes: a release replaced under the
    /// same version, twice without a start between or once after an unreadable record, makes it
    /// anew; a file of the person's in it stays and the start is not refused because of it.
    #[test]
    fn a_replacement_under_the_same_tag_makes_the_start_folders_links_anew() {
        let build = build_larp(FORGE);
        let key = Source::of(&build).key();
        for what in [
            "two replacements",
            "an unreadable record",
            "a file of the person's",
        ] {
            let dir = tempfile::tempdir().expect("a test folder");
            let data_folder = claimed(dir.path());
            let data = data_folder.path().to_owned();
            let sdl3 = data.join("tools/sdl3");
            fs::create_dir_all(&sdl3).expect("the sdl3 folder");
            fs::write(sdl3.join("SDL3.dll"), b"controller").expect("write SDL3.dll");
            let first = install_fork(
                &data,
                &build,
                &[
                    ("bin/larp.exe", b"first"),
                    ("bin/old.dll", b"old"),
                    ("top.txt", b"one"),
                ],
                7,
            );
            let exe = setup::prepare_build(&data_folder, &first, &sdl3)
                .unwrap_or_else(|error| panic!("{what}: {error}"));
            let ready = exe.parent().unwrap().parent().unwrap().to_owned();
            assert_eq!(
                fs::read(&exe).expect("the first program"),
                b"first",
                "{what}"
            );
            assert_eq!(
                names(&ready.join("bin")),
                ["SDL3.dll", "larp.exe", "old.dll"],
                "{what}"
            );
            if what == "two replacements" {
                let middle = install_fork(
                    &data,
                    &build,
                    &[
                        ("bin/larp.exe", b"second"),
                        ("bin/new.dll", b"new"),
                        ("top.txt", b"two"),
                    ],
                    8,
                );
                assert_eq!(middle.version, "v1.3.1", "{what}");
                let last = install_fork(
                    &data,
                    &build,
                    &[
                        ("bin/larp.exe", b"third"),
                        ("bin/newer.dll", b"newer"),
                        ("top.txt", b"three"),
                    ],
                    9,
                );
                let exe = setup::prepare_build(&data_folder, &last, &sdl3)
                    .unwrap_or_else(|error| panic!("{what}: {error}"));
                assert_eq!(
                    fs::read(&exe).expect("the last program"),
                    b"third",
                    "{what}"
                );
                assert_eq!(
                    names(&ready.join("bin")),
                    ["SDL3.dll", "larp.exe", "newer.dll"],
                    "{what}"
                );
                assert_eq!(
                    fs::read(ready.join("top.txt")).expect("the release's top file"),
                    b"three",
                    "{what}"
                );
                assert!(
                    fs::symlink_metadata(ready.join("bin/old.dll")).is_err(),
                    "{what}: no stale link"
                );
                continue;
            }
            let person = ready.join("bin/mine.txt");
            if what == "a file of the person's" {
                fs::write(&person, b"mine").expect("a file of the person's");
            }
            fs::write(
                data.join("tools")
                    .join(maker_folder(&key.to_string()))
                    .join(".installed.json"),
                b"not a record",
            )
            .expect("break the record");
            let second = install_fork(
                &data,
                &build,
                &[
                    ("bin/larp.exe", b"second"),
                    ("bin/new.dll", b"new"),
                    ("top.txt", b"two"),
                ],
                8,
            );
            let exe = setup::prepare_build(&data_folder, &second, &sdl3)
                .unwrap_or_else(|error| panic!("{what}: {error}"));
            assert_eq!(
                fs::read(&exe).expect("the second program"),
                b"second",
                "{what}"
            );
            let expected: &[&str] = if what == "a file of the person's" {
                &["SDL3.dll", "larp.exe", "mine.txt", "new.dll"]
            } else {
                &["SDL3.dll", "larp.exe", "new.dll"]
            };
            assert_eq!(names(&ready.join("bin")), expected, "{what}");
            assert_eq!(
                fs::read(ready.join("top.txt")).expect("the release's top file"),
                b"two",
                "{what}"
            );
            if what == "a file of the person's" {
                assert_eq!(
                    fs::read(&person).expect("the person's file stays"),
                    b"mine",
                    "{what}"
                );
            }
        }
    }
}

/// On Windows no repository larp starts yet: a saved link changes nothing outside its Sources row,
/// installed or not, so the official larp starts; lookups and installs say so and download
/// nothing.
#[cfg(windows)]
mod windows_link {
    use super::*;

    #[test]
    fn a_repository_larp_is_not_on_this_system_yet() {
        let dir = tempfile::tempdir().expect("a test folder");
        let data_folder = claimed(dir.path());
        let data = data_folder.path().to_owned();
        let updates = built_in(&dir.path().join("updates"));
        let card = nvidia_card();
        let link = FORGE;
        let build = build_larp(link);
        let mut settings = Settings::default();
        settings
            .sources
            .set_larp_repository(link)
            .expect("a repository link");
        settings.confirm_larp(&build);

        // A link only set, its larp not installed here: the official larp keeps starting and the
        // lookup refuses before any request, writing nothing.
        assert!(matches!(larp_choice(&settings, &data), Choice::Official));
        assert_eq!(larp_in_use(&settings, &data), None);
        let before = tree(&data);
        let files = start_files(&updates, Some(&card), &settings, &data)
            .expect("the official larp keeps starting");
        assert_eq!(
            files.larp.as_ref().expect("the official larp").version,
            "v1.3.1"
        );
        let refused = larp_update(
            &data,
            &build,
            System::Windows,
            Some(CardMaker::Nvidia),
            &Cancel::default(),
        )
        .expect_err("not on this system");
        assert!(
            refused.to_string().contains(
                "the larp from https://forge.example/maker/larp cannot start on this system yet"
            ),
            "{refused}"
        );
        assert_eq!(tree(&data), before);

        // Installed and confirmed: a saved link still changes nothing outside its own row, so the
        // official larp starts as if no link were set, and nothing is downloaded again.
        let archive = larp_zip(b"windows larp");
        let forge = Forge::start();
        let asset = served(
            &forge,
            "larp-v1.3.1-windows-FULL.zip",
            &archive,
            7,
            Some(&digest_of(&archive)),
            DATE,
        );
        forge.put(
            &larp_releases_path(link),
            Answer::Body(json!([release_of("v1.3.1", false, DATE, &[asset])]).to_string()),
        );
        let update = larp_update_with(
            &forge.pace(),
            &data,
            &build,
            System::Windows,
            Some(CardMaker::Nvidia),
            &Cancel::default(),
        )
        .expect("the lookup")
        .expect("an offer");
        let installed_larp = install_update_with(
            &forge.conduct(),
            &data,
            &build,
            &update,
            &Cancel::default(),
            &mut |_| {},
        )
        .expect("the install");
        assert!(installed_larp.root.join("bin/larp.exe").is_file());
        assert!(matches!(larp_choice(&settings, &data), Choice::Official));
        assert_eq!(larp_in_use(&settings, &data), None);
        let files =
            start_files(&updates, Some(&card), &settings, &data).expect("the official larp starts");
        assert_eq!(
            files.larp.as_ref().expect("the official larp").version,
            "v1.3.1"
        );
        assert_eq!(files.build, None);
        let asked = forge.asked().len();
        let before_install = tree(&data);
        let refused = install_update(
            &data_folder,
            &build,
            &update,
            &Cancel::default(),
            &mut |_| {},
        )
        .expect_err("not on this system");
        assert!(
            matches!(&refused, InstallError::Source { .. })
                && refused
                    .to_string()
                    .contains("cannot start on this system yet"),
            "{refused:?}"
        );
        assert_eq!(forge.asked().len(), asked);
        assert_eq!(tree(&data), before_install);
    }
}
