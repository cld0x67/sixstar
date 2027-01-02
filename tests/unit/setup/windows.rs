//! The tests of `engine::setup` on Windows that need its test door: a local server without HTTPS.
//! larp's package and `SDL3.dll` are archives of the tests' own with the layout of larp's Windows
//! FULL archives.

use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::net::SocketAddr;
use std::os::windows::fs::OpenOptionsExt;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::digest;
use serde_json::{Value, json};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;

use super::*;
use crate::engine::builds::{self, Installed, Release, Source};
use crate::engine::fetch::{Archive, Conduct, Download, Kind, Package};
use crate::engine::hardware::{Card, Driver, DriverId, Kind as CardKind, Maker};
use crate::engine::launch;
use crate::engine::list::{Lists, System};
use crate::engine::state::{Folders, Settings, Sources, State};
use crate::engine::test_server::{Server, head, send_file};

/// larp's complete Windows package, below its one folder.
const COMPLETE: [&str; 10] = [
    "Larp/bin/larp.exe",
    "Larp/bin/launch.ps1",
    "Larp/bin/shader-replace/a.bin",
    "Larp/bin/D3D12/D3D12Core.dll",
    "Larp/bin/D3D12/d3d12SDKLayers.dll",
    "Larp/bin/dlss/nvngx_dlss.dll",
    "Larp/bin/fsr/amd_fidelityfx_loader_dx12.dll",
    "Larp/bin/msvcp140.dll",
    "Larp/bin/vcruntime140.dll",
    "Larp/bin/vcruntime140_1.dll",
];

/// An archive whose files each hold their own name.
fn zip(names: &[&str]) -> Vec<u8> {
    let files: Vec<(&str, &str)> = names.iter().map(|name| (*name, *name)).collect();
    zip_of(&files)
}

fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        archive
            .start_file(*name, SimpleFileOptions::default())
            .expect("start a file");
        archive.write_all(content.as_bytes()).expect("pack a file");
    }
    archive.finish().expect("end the archive").into_inner()
}

fn sha256(bytes: &[u8]) -> Sha256 {
    let digest = digest::digest(&digest::SHA256, bytes);
    let bytes: [u8; 32] = digest.as_ref().try_into().expect("32 bytes");
    Sha256::from(bytes)
}

/// A data folder and a server that serves each package made here.
struct Fixture {
    _folder: TempDir,
    data: PathBuf,
    server: Server,
    served: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

impl Fixture {
    fn new() -> Self {
        let folder = TempDir::with_prefix("setup-").expect("a folder for the test");
        let data = fs::canonicalize(folder.path())
            .expect("the folder exists")
            .join("data");
        fs::create_dir_all(&data).expect("make the data folder");
        let served: Arc<Mutex<BTreeMap<String, Vec<u8>>>> = Arc::default();
        let files = Arc::clone(&served);
        let server = Server::start(move |_, request, stream| {
            let file = files
                .lock()
                .expect("the served files")
                .get(&request.path)
                .cloned();
            match file {
                Some(file) => send_file(stream, request, &file, "\"v1\"", None),
                None => head(stream, "404 Not Found", "Content-Length: 0\r\n"),
            }
        });
        Self {
            _folder: folder,
            data,
            server,
            served,
        }
    }

    fn package(&self, name: &str, version: &str, file: Vec<u8>) -> Package {
        let path = format!("/{name}-{version}");
        let package = Package {
            name: name.to_owned(),
            version: version.to_owned(),
            addresses: vec![self.server.address(&path[1..])],
            size: u64::try_from(file.len()).expect("a small file"),
            sha256: sha256(&file),
            kind: Kind::Zip,
            unpacked_size: 1 << 20,
        };
        self.served
            .lock()
            .expect("the served files")
            .insert(path, file);
        package
    }

    /// larp of `version` packed from `names`, and `SDL3.dll`.
    fn files(&self, version: &str, names: &[&str]) -> Files {
        Files {
            larp: Some(self.package(LARP_PACKAGE, version, zip(names))),
            build: None,
            maker: Some(CardMaker::Nvidia),
            sdl3: self.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"])),
            direct3d: None,
        }
    }

    fn prepare_with(
        &self,
        door: SocketAddr,
        files: &Files,
        cancel: &Cancel,
    ) -> (Result<Ready, SetupError>, Vec<Event>) {
        let mut events = Vec::new();
        let ready = prepare_with(
            &fetch::Conduct::through(door),
            &self.data,
            files,
            cancel,
            &mut |event| events.push(event),
        );
        (ready, events)
    }

    fn prepare(&self, files: &Files) -> (Result<Ready, SetupError>, Vec<Event>) {
        self.prepare_with(self.server.door, files, &Cancel::default())
    }

    /// Where the larp folder of `files` lies, `SDL3.dll` in version 3.
    fn larp_folder(&self, files: &Files) -> PathBuf {
        self.data
            .join("tools")
            .join(".setup")
            .join("larp")
            .join(folder_name(files))
    }

    /// The same release versions as [`Self::files`], packed from other bytes: `larp.exe` or
    /// `SDL3.dll` holds `content`.
    fn repacked(&self, changed: Part, content: &str) -> Files {
        let name = match changed {
            Part::Larp => "Larp/bin/larp.exe",
            Part::Build | Part::Direct3d => {
                unreachable!("a repacked build is not an official package")
            }
            Part::ControllerSupport => "SDL3.dll",
        };
        let pack = |names: &[&str]| {
            let files: Vec<(&str, &str)> = names
                .iter()
                .map(|file| (*file, if *file == name { content } else { *file }))
                .collect();
            zip_of(&files)
        };
        Files {
            larp: Some(self.package(LARP_PACKAGE, "v1", pack(&COMPLETE))),
            build: None,
            maker: Some(CardMaker::Nvidia),
            sdl3: self.package(SDL3_PACKAGE, "3", pack(&["SDL3.dll"])),
            direct3d: None,
        }
    }
}

/// The larp folder's name for `files`: the two versions, then the first 16 digits of each
/// package's checksum.
fn folder_name(files: &Files) -> String {
    let official = files.larp.as_ref().expect("the official larp");
    let larp = official.sha256.to_string();
    let sdl3 = files.sdl3.sha256.to_string();
    format!("{}+3+{}+{}", official.version, &larp[..16], &sdl3[..16])
}

/// The official larp's package of `files`, to change in a test.
fn larp_mut(files: &mut Files) -> &mut Package {
    files.larp.as_mut().expect("the official larp's package")
}

/// A version's record as Linux writes it: an OS name is `{"Unix":[bytes]}`, which this system
/// refuses to read.
fn linux_record(entries: &[(&str, u64)]) -> String {
    let sha = "ab".repeat(32);
    let entries: Vec<String> = entries
        .iter()
        .map(|(name, size)| {
            let bytes: Vec<u8> = name.bytes().collect();
            format!(
                r#"[{{"Unix":{bytes:?}}},{{"File":{{"size":{size},"sha256":"{sha}","executable":true}}}}]"#
            )
        })
        .collect();
    format!(
        r#"{{"sha256":"{sha}","kind":"Zip","entries":[{}]}}"#,
        entries.join(",")
    )
}

/// A data folder that Linux also uses keeps Linux's packages and larp folder: Windows brings its
/// own `larp-windows` and `sdl3-windows` and touches neither, and the next start asks for nothing.
#[test]
fn a_data_folder_used_by_linux_too_keeps_linuxs_packages_and_larp_folder() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let mut linux = Vec::new();
    for (folder, name, data) in [
        (
            "tools/larp/v1",
            "Larp/bin/larp.exe",
            b"linux larp".as_slice(),
        ),
        ("tools/sdl3/3", "SDL3.dll", b"linux sdl3".as_slice()),
    ] {
        let package = fixture.data.join(folder);
        let file = package.join("files").join(name);
        fs::create_dir_all(file.parent().expect("a folder")).expect("make the folder");
        fs::write(&file, data).expect("write the file");
        let record = package.join("record.json");
        fs::write(&record, linux_record(&[(name, data.len() as u64)])).expect("write the record");
        linux.push((package, name.to_owned(), data.to_vec(), record));
    }
    let linux_folder = fixture.data.join("tools/.setup/larp/v1+3");
    fs::create_dir_all(linux_folder.join("bin")).expect("make the folder");
    fs::write(linux_folder.join("bin/larp.exe"), b"linux prepared").expect("write the file");

    let ready = fixture.prepare(&files).0.expect("the Windows setup");
    assert_eq!(ready.larp, fixture.larp_folder(&files));
    assert_ne!(ready.larp, linux_folder);
    assert_eq!(still_to_download(&fixture.data, &files), 0);
    // Windows' packages are in their own folders.
    assert!(
        fixture
            .data
            .join(format!("tools/{LARP_PACKAGE}/v1/files/Larp/bin/larp.exe"))
            .is_file()
    );
    assert!(
        fixture
            .data
            .join(format!("tools/{SDL3_PACKAGE}/3/files/SDL3.dll"))
            .is_file()
    );
    let check_linux = |fixture: &Fixture| {
        for (package, name, data, record) in &linux {
            assert_eq!(
                fs::read(package.join("files").join(name)).expect("the Linux file"),
                *data
            );
            assert!(
                fs::read_to_string(record)
                    .expect("the Linux record")
                    .contains("\"Unix\"")
            );
        }
        assert_eq!(
            fs::read(linux_folder.join("bin/larp.exe")).expect("the Linux larp folder"),
            b"linux prepared"
        );
        let kept: Vec<_> = fs::read_dir(fixture.data.join("tools"))
            .expect("list the tools folder")
            .filter_map(|entry| {
                let name = entry.expect("an entry").file_name();
                name.to_str()
                    .filter(|name| name.starts_with(".kept-"))
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(kept, Vec::<String>::new(), "a folder was set aside");
    };
    check_linux(&fixture);

    let requests = fixture.server.requests().len();
    let again = fixture.prepare(&files).0.expect("the next Windows setup");
    assert_eq!(again, ready);
    assert_eq!(fixture.server.requests().len(), requests, "asked for more");
    check_linux(&fixture);
}

/// Every file below `root` with its bytes.
fn contents(root: &Path) -> BTreeMap<String, Vec<u8>> {
    listing(root)
        .into_iter()
        .filter(|(_, folder)| !folder)
        .map(|(name, _)| {
            let bytes = fs::read(root.join(&name)).expect("read a file");
            (name, bytes)
        })
        .collect()
}

/// Puts another file in the place of `path`, whose hard links keep the old one.
fn replace_file(path: &Path, bytes: &[u8]) {
    fs::remove_file(path).expect("take a file away");
    fs::write(path, bytes).expect("write another in its place");
}

/// Every entry below `root`, `/` between the names, with whether it is a folder; a link fails the
/// test.
fn listing(root: &Path) -> Vec<(String, bool)> {
    fn walk(root: &Path, folder: &Path, found: &mut Vec<(String, bool)>) {
        for entry in fs::read_dir(folder).expect("list a folder") {
            let path = entry.expect("an entry").path();
            let kind = fs::symlink_metadata(&path)
                .expect("the entry's kind")
                .file_type();
            assert!(!kind.is_symlink(), "{} is a link", path.display());
            let name = path
                .strip_prefix(root)
                .expect("below the root")
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            found.push((name, kind.is_dir()));
            if kind.is_dir() {
                walk(root, &path, found);
            }
        }
    }
    let mut found = Vec::new();
    walk(root, root, &mut found);
    found.sort();
    found
}

#[test]
fn from_an_empty_data_folder_larp_and_sdl3_come_and_make_a_larp_folder_without_links() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let (ready, events) = fixture.prepare(&files);
    let ready = ready.expect("the setup");
    let larp = fixture.larp_folder(&files);
    let game = fixture.data.join("game");
    assert_eq!(
        ready,
        Ready {
            larp_exe: larp.join("bin").join("larp.exe"),
            larp: larp.clone(),
            maker: Some(CardMaker::Nvidia),
            saves: game.join("data"),
            caches: game.join("cache").join("larp-windows"),
            official: true,
            set_aside: BTreeSet::new(),
            put_back: BTreeSet::new(),
        }
    );
    assert_eq!(
        events.first(),
        Some(&Event::Plan(vec![
            Planned {
                part: Part::Larp,
                version: "v1".to_owned(),
                is_here: false,
                download: files.larp.as_ref().expect("the official larp").size,
                size: files.larp.as_ref().expect("the official larp").size,
            },
            Planned {
                part: Part::ControllerSupport,
                version: "3".to_owned(),
                is_here: false,
                download: files.sdl3.size,
                size: files.sdl3.size,
            },
        ]))
    );
    for part in [Part::Larp, Part::ControllerSupport] {
        assert!(
            events.iter().any(|event| matches!(
                event,
                Event::Fetching { part: fetched, progress }
                    if *fetched == part && progress.step == Step::Downloading && progress.total > 0
            )),
            "{part}: {events:?}"
        );
    }
    assert_eq!(
        events.get(events.len().saturating_sub(3)..),
        Some(
            [
                Event::Preparing { part: Part::Larp },
                Event::Done { part: Part::Larp },
                Event::Done {
                    part: Part::ControllerSupport,
                },
            ]
            .as_slice()
        )
    );
    let entries = [
        ("bin", true),
        ("bin/D3D12", true),
        ("bin/D3D12/D3D12Core.dll", false),
        ("bin/D3D12/d3d12SDKLayers.dll", false),
        ("bin/SDL3.dll", false),
        ("bin/dlss", true),
        ("bin/dlss/nvngx_dlss.dll", false),
        ("bin/fsr", true),
        ("bin/fsr/amd_fidelityfx_loader_dx12.dll", false),
        ("bin/larp.exe", false),
        ("bin/launch.ps1", false),
        ("bin/msvcp140.dll", false),
        ("bin/shader-replace", true),
        ("bin/shader-replace/a.bin", false),
        ("bin/vcruntime140.dll", false),
        ("bin/vcruntime140_1.dll", false),
    ];
    let expected: Vec<(String, bool)> = entries
        .iter()
        .map(|(name, folder)| ((*name).to_owned(), *folder))
        .collect();
    assert_eq!(listing(&larp), expected);
    assert_eq!(
        fs::read_to_string(larp.join("bin").join("SDL3.dll")).expect("read SDL3.dll"),
        "SDL3.dll"
    );
    assert_eq!(
        fs::read_to_string(larp.join("bin").join("larp.exe")).expect("read larp.exe"),
        "Larp/bin/larp.exe"
    );
    assert!(ready.saves.is_dir() && ready.caches.is_dir());

    // A finished setup needs no network.
    let requests = fixture.server.requests().len();
    let (again, events) = fixture.prepare(&files);
    assert_eq!(again.expect("the second setup"), ready);
    assert_eq!(fixture.server.requests().len(), requests);
    let Some(Event::Plan(plan)) = events.first() else {
        panic!("no plan first: {events:?}")
    };
    assert!(plan.iter().all(|planned| planned.download == 0), "{plan:?}");
}

#[test]
fn a_package_short_of_any_part_is_refused_with_that_part_named() {
    let fixture = Fixture::new();
    let mut cases: Vec<(String, Vec<&str>, &str)> = [
        "bin\\larp.exe",
        "bin\\shader-replace",
        "bin\\D3D12\\D3D12Core.dll",
        "bin\\dlss",
        "bin\\fsr",
        "bin\\msvcp140.dll",
        "bin\\vcruntime140.dll",
        "bin\\vcruntime140_1.dll",
    ]
    .into_iter()
    .enumerate()
    .map(|(number, missing)| {
        let inside = format!("Larp/{}", missing.replace('\\', "/"));
        let names = COMPLETE
            .into_iter()
            .filter(|name| *name != inside && !name.starts_with(&format!("{inside}/")))
            .collect();
        (format!("short{number}"), names, missing)
    })
    .collect();
    // A source-code archive, and the UPDATE archive without the package's folders.
    cases.push((
        "source".to_owned(),
        vec!["larp-1.3.1/Cargo.toml", "larp-1.3.1/apps/larp/src/main.rs"],
        "bin\\larp.exe",
    ));
    cases.push((
        "update".to_owned(),
        vec!["Larp/BUILD.txt", "Larp/bin/larp.exe", "Larp/bin/launch.ps1"],
        "bin\\shader-replace",
    ));
    for (version, names, missing) in cases {
        let files = fixture.files(&version, &names);
        let (ready, _) = fixture.prepare(&files);
        assert!(
            matches!(
                &ready,
                Err(SetupError::Incomplete { part: Part::Larp, missing: found })
                    if found == Path::new(missing)
            ),
            "{version}: {ready:?}"
        );
        assert!(!fixture.larp_folder(&files).exists(), "{version}");
    }
}

#[test]
fn the_larp_folder_before_stays_until_a_new_one_is_whole() {
    let fixture = Fixture::new();
    let whole = fixture.files("v1", &COMPLETE);
    let first = fixture.prepare(&whole).0.expect("the first setup");
    let before = listing(&first.larp);
    let broken: Vec<&str> = COMPLETE
        .into_iter()
        .filter(|name| !name.starts_with("Larp/bin/fsr/"))
        .collect();
    let broken = fixture.files("v2", &broken);
    let (second, _) = fixture.prepare(&broken);
    assert!(
        matches!(&second, Err(SetupError::Incomplete { .. })),
        "{second:?}"
    );
    assert_eq!(listing(&first.larp), before);
    assert!(!fixture.larp_folder(&broken).exists());

    // A larp folder that lost a part is made whole again.
    fs::remove_dir_all(first.larp.join("bin").join("fsr")).expect("take a part away");
    let again = fixture
        .prepare(&fixture.files("v1", &COMPLETE))
        .0
        .expect("the setup again");
    assert_eq!(again, first);
    assert_eq!(listing(&first.larp), before);
    let setup = fixture.data.join("tools").join(".setup").join("larp");
    let left: Vec<String> = fs::read_dir(&setup)
        .expect("list the larp folders")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(left, [folder_name(&whole)]);
}

/// Asked from beside a Play whose setup ends, here with an error: the released program takes no
/// address without HTTPS.
#[test]
fn a_setup_is_shown_as_one_until_its_play_is_over() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let folder = TempDir::with_prefix("claimed-").expect("a folder for the test");
    let root = folder.path();
    let game = root.join("game");
    fs::create_dir_all(&game).expect("make the game's folder");
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("claimed"),
    })
    .expect("open the state");
    state.settings_mut().game_exe = Some(game.join("game.exe"));
    state.settings_mut().game_folder = Some(game);
    let data = state.judge().expect("judge the data folder");
    let claimed = data.path().to_owned();
    let asked = || launch::holder(&claimed).expect("ask the locks");
    assert_eq!(asked(), None);
    let mut seen = Vec::new();
    let result = prepare(&data, &files, &Cancel::default(), &mut |_| {
        seen.push(asked());
    });
    assert!(result.is_err(), "{result:?}");
    assert!(!seen.is_empty(), "the setup got as far as its plan");
    let setup = Some(launch::Holder::Setup);
    assert!(seen.iter().all(|now| *now == setup), "{seen:?}");
    assert_eq!(asked(), setup, "between the setup and the game");
    drop(data);
    let start = Instant::now();
    while asked().is_some() {
        assert!(start.elapsed() < Duration::from_secs(20), "still held");
    }
}

/// A setup takes the game lock for its whole work, and a judgement that already holds its setup
/// mark runs again without waiting for itself.
#[test]
fn a_setup_holds_the_game_lock_and_reuses_its_own_mark() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let folder = TempDir::with_prefix("locked-").expect("a folder for the test");
    let root = folder.path();
    let game = root.join("game");
    fs::create_dir_all(&game).expect("make the game's folder");
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("claimed"),
    })
    .expect("open the state");
    state.settings_mut().game_exe = Some(game.join("game.exe"));
    state.settings_mut().game_folder = Some(game);
    let data = state.judge().expect("judge the data folder");
    let claimed = data.path().to_owned();
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(claimed.join("game.lock"))
        .expect("open the game lock");
    lock.try_lock().expect("hold the game lock");

    let mut seen = 0;
    let result = prepare(&data, &files, &Cancel::default(), &mut |_| seen += 1);
    assert!(matches!(result, Err(SetupError::Busy)), "{result:?}");
    assert_eq!(seen, 0);
    assert!(!claimed.join("tools").exists());
    assert!(!claimed.join("game").exists());

    drop(lock);
    let cancel = Cancel::default();
    cancel.cancel();
    let result = prepare(&data, &files, &cancel, &mut |_| {});
    assert!(
        result.is_err() && !matches!(&result, Err(SetupError::Busy)),
        "a setup waited for its own mark: {result:?}"
    );
}

/// A virus scanner takes a part of larp away; the next setup brings it back around the mod, the
/// library and the log that came into the folder since.
#[test]
fn a_larp_folder_that_lost_a_part_keeps_what_a_person_put_into_it() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let larp = fixture.prepare(&files).0.expect("the first setup").larp;
    let bin = larp.join("bin");
    let own = [
        (bin.join("mods").join("own.asi"), "own"),
        (larp.join("logs").join("play.log"), "a run"),
    ];
    for (path, content) in &own {
        fs::create_dir_all(path.parent().expect("a folder")).expect("make the folder");
        fs::write(path, content).expect("write the file");
    }
    let library = bin.join("dlss").join("nvngx_dlss.dll");
    replace_file(&library, b"a newer one");
    let whole = contents(&larp);
    fs::remove_dir_all(bin.join("fsr")).expect("take a folder away");
    fs::remove_file(bin.join("vcruntime140.dll")).expect("take a file away");

    let again = fixture.prepare(&files).0.expect("the setup again");
    assert_eq!(again.larp, larp);
    assert_eq!(contents(&larp), whole);
    let beside = fs::read_dir(larp.parent().expect("the larp folders"))
        .expect("list the larp folders")
        .count();
    assert_eq!(beside, 1);
}

/// The folder's name tells packages of the same versions apart by their checksums, and stays far
/// below what a Windows path can hold.
#[test]
fn the_larp_folder_is_named_by_the_versions_and_both_checksums() {
    const LARP: &str = "0123456789abcdef0000000000000000000000000000000000000000000000ff";
    const OTHER_LARP: &str = "1123456789abcdef0000000000000000000000000000000000000000000000ff";
    const SDL3: &str = "fedcba98765432100000000000000000000000000000000000000000000000ff";
    const OTHER_SDL3: &str = "eedcba98765432100000000000000000000000000000000000000000000000ff";
    let package = |name: &str, version: &str, sha256: &str| Package {
        name: name.to_owned(),
        version: version.to_owned(),
        addresses: Vec::new(),
        size: 1,
        sha256: sha256.parse().expect("a checksum"),
        kind: Kind::Zip,
        unpacked_size: 1,
    };
    let files = |larp: &str, sdl3: &str| Files {
        larp: Some(package(LARP_PACKAGE, "v1.3.1", larp)),
        build: None,
        maker: Some(CardMaker::Nvidia),
        sdl3: package(SDL3_PACKAGE, "3.4.22", sdl3),
        direct3d: None,
    };
    for (larp, sdl3, name) in [
        (
            LARP,
            SDL3,
            "v1.3.1+3.4.22+0123456789abcdef+fedcba9876543210",
        ),
        (
            OTHER_LARP,
            SDL3,
            "v1.3.1+3.4.22+1123456789abcdef+fedcba9876543210",
        ),
        (
            LARP,
            OTHER_SDL3,
            "v1.3.1+3.4.22+0123456789abcdef+eedcba9876543210",
        ),
    ] {
        assert_eq!(
            prepared_larp(Path::new("data"), &files(larp, sdl3)),
            Some(Path::new("data/tools/.setup/larp").join(name))
        );
    }
}

/// The program and the library beside it that the launch plan of `ready` names.
fn planned(fixture: &Fixture, ready: &Ready) -> [String; 2] {
    let start = launch::plan(&launch::Inputs {
        settings: &Settings::default(),
        preset: &[],
        ready,
        exe: &fixture.data.join("game.exe"),
        data_folder: &fixture.data,
        log: &fixture.data.join("run.log"),
        build: None,
    })
    .expect("the launch plan");
    assert_eq!(start.folder, ready.larp);
    [
        start.program.clone(),
        start.program.with_file_name("SDL3.dll"),
    ]
    .map(|file| fs::read_to_string(file).expect("read a file of the plan"))
}

/// Another package of the same versions, of larp, of `SDL3.dll` or for another card maker, is
/// what the next start runs, and the folder made before keeps every byte.
#[test]
fn a_changed_package_of_the_same_versions_is_the_one_that_starts() {
    let fixture = Fixture::new();
    let first = fixture.files("v1", &COMPLETE);
    let before = fixture.prepare(&first).0.expect("the first setup");
    assert_eq!(
        planned(&fixture, &before),
        ["Larp/bin/larp.exe", "SDL3.dll"]
    );
    let kept = contents(&before.larp);

    for (what, changed, content, maker, expected) in [
        (
            "larp",
            Part::Larp,
            "another larp",
            CardMaker::Nvidia,
            ["another larp", "SDL3.dll"],
        ),
        (
            "SDL3.dll",
            Part::ControllerSupport,
            "another SDL3",
            CardMaker::Nvidia,
            ["Larp/bin/larp.exe", "another SDL3"],
        ),
        (
            "the card",
            Part::Larp,
            "larp for AMD cards",
            CardMaker::Amd,
            ["larp for AMD cards", "SDL3.dll"],
        ),
    ] {
        let files = Files {
            maker: Some(maker),
            ..fixture.repacked(changed, content)
        };
        let _ = &files;
        let ready = fixture.prepare(&files).0.expect(what);
        assert_eq!(ready.larp, fixture.larp_folder(&files), "{what}");
        assert_eq!(ready.maker, files.maker, "{what}");
        assert_eq!(planned(&fixture, &ready), expected, "{what}");
        assert_eq!(proved_larp(&fixture.data, &files), Some(ready.larp));
        assert_eq!(contents(&before.larp), kept, "{what}");
    }
}

/// The same packages from addresses the person added make the very folder that the list's
/// addresses name: its name and its proof hold for both, and the next setup fetches nothing.
#[test]
fn a_personal_address_changes_neither_the_larp_folders_name_nor_its_proof() {
    let fixture = Fixture::new();
    let listed = fixture.files("v1", &COMPLETE);
    let mut personal = listed.clone();
    for (package, path) in [
        (
            personal.larp.as_mut().expect("the official larp's package"),
            "personal-larp",
        ),
        (&mut personal.sdl3, "personal-sdl3"),
    ] {
        let mut served = fixture.served.lock().expect("the served files");
        let file = served
            .get(&format!("/{}-{}", package.name, package.version))
            .cloned()
            .expect("the package is served");
        served.insert(format!("/{path}"), file);
        package.addresses.insert(0, fixture.server.address(path));
    }

    let ready = fixture.prepare(&personal).0.expect("the setup");
    let asked: Vec<String> = fixture
        .server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .collect();
    assert_eq!(asked, ["/personal-larp", "/personal-sdl3"]);
    assert_eq!(ready.larp, fixture.larp_folder(&listed));
    for files in [&personal, &listed] {
        assert_eq!(
            prepared_larp(&fixture.data, files).expect("the official larp"),
            ready.larp
        );
        assert_eq!(
            proved_larp(&fixture.data, files).as_ref(),
            Some(&ready.larp)
        );
        assert_eq!(still_to_download(&fixture.data, files), 0);
    }
    assert_eq!(fixture.prepare(&listed).0.expect("the next setup"), ready);
    assert_eq!(fixture.server.requests().len(), 2);
}

/// A replacement that cannot be downloaded leaves the larp before it ready, without a network.
#[test]
fn a_failed_replacement_leaves_the_larp_before_it_ready() {
    let fixture = Fixture::new();
    let first = fixture.files("v1", &COMPLETE);
    let before = fixture.prepare(&first).0.expect("the first setup");
    let kept = contents(&before.larp);

    let mut damaged = fixture.repacked(Part::Larp, "another larp");
    larp_mut(&mut damaged).sha256 = sha256(b"what the list names");
    let (failed, _) = fixture.prepare(&damaged);
    assert!(
        matches!(
            failed,
            Err(SetupError::Fetch {
                part: Part::Larp,
                source: FetchError::WrongSha256 { .. },
                ..
            })
        ),
        "{failed:?}"
    );
    assert!(!fixture.larp_folder(&damaged).exists());

    let requests = fixture.server.requests().len();
    let again = fixture.prepare(&first).0.expect("the setup before");
    assert_eq!(again, before);
    assert_eq!(fixture.server.requests().len(), requests);
    assert_eq!(contents(&before.larp), kept);
}

/// A data folder with a larp folder named by the versions alone: the next setup makes the one
/// named by the checksums too from the packages that are there, and the old one and the saves
/// keep their bytes.
#[test]
fn a_larp_folder_named_by_the_versions_alone_is_left_and_a_new_one_made() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let ready = fixture.prepare(&files).0.expect("the packages");
    let old = ready.larp.with_file_name("v1+3");
    fs::rename(&ready.larp, &old).expect("name the folder as before");
    replace_file(&old.join("bin").join("larp.exe"), b"the larp before");
    fs::create_dir_all(old.join("logs")).expect("make its logs");
    fs::write(old.join("logs").join("play.log"), "a run").expect("write its log");
    fs::write(ready.saves.join("save.bin"), "a save").expect("write a save");
    let (old_files, saves) = (contents(&old), contents(&ready.saves));

    let requests = fixture.server.requests().len();
    let after = fixture
        .prepare(&files)
        .0
        .expect("the setup after the update");
    assert_eq!(
        fixture.server.requests().len(),
        requests,
        "nothing to fetch"
    );
    assert_eq!(after.larp, fixture.larp_folder(&files));
    assert_eq!(planned(&fixture, &after), ["Larp/bin/larp.exe", "SDL3.dll"]);
    assert_eq!(contents(&old), old_files);
    assert_eq!(contents(&after.saves), saves);
}

/// Only a folder that holds what the packages brought, each file unchanged and nothing beside
/// them in `bin\`, is proved. One that is whole by its names alone is kept from the system check,
/// which still gets one with a part missing, to name the part.
#[test]
fn only_an_unchanged_larp_folder_of_the_packages_is_proved() {
    type Change = fn(&Path);
    let bin = |larp: &Path| larp.join("bin");
    let changes: [(&str, Change, bool); 9] = [
        ("nothing", |_| {}, true),
        (
            "a log beside bin",
            |bin| {
                let logs = bin.with_file_name("logs");
                fs::create_dir_all(&logs).expect("make the logs");
                fs::write(logs.join("play.log"), "a run").expect("write a log");
            },
            true,
        ),
        (
            "larp.exe with as many other bytes",
            |bin| replace_file(&bin.join("larp.exe"), b"Larp/bin/larp.EXE"),
            false,
        ),
        (
            "larp.exe with more bytes",
            |bin| replace_file(&bin.join("larp.exe"), b"Larp/bin/larp.exe and more"),
            false,
        ),
        (
            "SDL3.dll with other bytes",
            |bin| replace_file(&bin.join("SDL3.dll"), b"SDL3.DLL"),
            false,
        ),
        (
            "a library deeper down with other bytes",
            |bin| replace_file(&bin.join("D3D12/d3d12SDKLayers.dll"), &[b'x'; 33]),
            false,
        ),
        (
            "no SDL3.dll",
            |bin| fs::remove_file(bin.join("SDL3.dll")).expect("take it away"),
            false,
        ),
        (
            "a library nobody packed beside larp.exe",
            |bin| fs::write(bin.join("version.dll"), "MZ").expect("write a library"),
            false,
        ),
        (
            "a folder nobody packed in bin",
            |bin| fs::create_dir_all(bin.join("larp.exe.local")).expect("make a folder"),
            false,
        ),
    ];
    for (what, change, proved) in changes {
        let fixture = Fixture::new();
        let files = fixture.files("v1", &COMPLETE);
        let larp = fixture.prepare(&files).0.expect("the setup").larp;
        change(&bin(&larp));
        let expected = proved.then_some(larp);
        assert_eq!(proved_larp(&fixture.data, &files), expected, "{what}");
        assert_eq!(larp_to_check(&fixture.data, &files), expected, "{what}");
    }

    // A part away: the check gets the folder, and names the part.
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let larp = fixture.prepare(&files).0.expect("the setup").larp;
    fs::remove_dir_all(bin(&larp).join("fsr")).expect("take a part away");
    assert_eq!(proved_larp(&fixture.data, &files), None);
    assert_eq!(larp_to_check(&fixture.data, &files), Some(larp.clone()));

    // Whole again by its names, but not from these packages: one of them is another by now.
    fixture.prepare(&files).0.expect("the setup again");
    assert_eq!(proved_larp(&fixture.data, &files), Some(larp));
    let record = fixture
        .data
        .join(format!("tools/{LARP_PACKAGE}/v1/record.json"));
    fs::remove_file(record).expect("take the package's record away");
    assert_eq!(proved_larp(&fixture.data, &files), None);
    assert_eq!(larp_to_check(&fixture.data, &files), None);

    // Before the first setup there is a place and nothing there.
    let empty = Fixture::new();
    assert_eq!(proved_larp(&empty.data, &files), None);
    assert_eq!(
        larp_to_check(&empty.data, &files),
        Some(empty.larp_folder(&files))
    );
}

#[test]
fn a_list_without_a_larp_for_windows_or_for_the_card_says_so() {
    let folder = TempDir::with_prefix("list-").expect("a folder for the test");
    let updates = Updates::start(
        Lists::open(folder.path()),
        folder.path(),
        None,
        false,
        |_| {},
    )
    .expect("the update thread");
    let folder = TempDir::with_prefix("list-chosen-").expect("a folder for the test");
    let data = folder.path();
    let mut settings = Settings::default();
    settings.build = Some("fast".into());
    assert_eq!(
        Files::for_start_chosen(&updates, None, &settings, data),
        Err(FilesError::BuildNotInstalled {
            id: "fast".into(),
            name: None
        })
    );
    settings.build = None;
    assert_eq!(
        Files::for_start_chosen(&updates, None, &settings, data),
        Err(FilesError::NoLarpForCard)
    );
    // The list's Windows releases differ by maker: a card of no maker gets none.
    let for_card = Files::for_start(&updates, None, &Sources::default());
    assert_eq!(for_card, Err(FilesError::NoLarpForCard));
    let for_windows = updates.with_start(None, |list, kept| {
        let mut list = list.clone();
        list.larp.retain(|larp| larp.system != System::Windows);
        let files = Files::from_list(&list, &kept, &Sources::default())?;
        files.require_official(&list)
    });
    assert_eq!(for_windows, Err(FilesError::NoLarpForWindows));
    assert_eq!(
        FilesError::NoLarpForWindows.to_string(),
        "the signed list names no larp for Windows"
    );
}

#[test]
fn a_cancel_ends_the_setup_within_a_second_and_the_next_call_goes_on() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let served = fixture.served.lock().expect("the served files").clone();
    let larp_path = format!("/{LARP_PACKAGE}-v1");
    let larp = served.get(&larp_path).cloned().expect("larp is served");
    let half = larp.len() / 2;
    let asked_path = larp_path.clone();
    // The first answer for larp stops halfway and holds the connection; every other is whole.
    let stalling = Server::start(move |_, request, stream| {
        if request.path == asked_path && request.from.is_none() {
            head(
                stream,
                "200 OK",
                &format!("Content-Length: {}\r\nETag: \"v1\"\r\n", larp.len()),
            )?;
            stream.write_all(&larp[..half])?;
            stream.flush()?;
            thread::sleep(Duration::from_secs(20));
            return Ok(());
        }
        match served.get(&request.path) {
            Some(file) => send_file(stream, request, file, "\"v1\"", None),
            None => head(stream, "404 Not Found", "Content-Length: 0\r\n"),
        }
    });
    let mut stalled = files;
    larp_mut(&mut stalled).addresses = vec![stalling.address(&format!("{LARP_PACKAGE}-v1"))];
    stalled.sdl3.addresses = vec![stalling.address(&format!("{SDL3_PACKAGE}-3"))];
    let cancel = Cancel::default();
    let mut asked = None;
    let mut events = Vec::new();
    let ready = prepare_with(
        &fetch::Conduct::through(stalling.door),
        &fixture.data,
        &stalled,
        &cancel,
        &mut |event| {
            if let Event::Fetching {
                part: Part::Larp,
                progress,
            } = &event
                && progress.step == Step::Downloading
                && progress.done > 0
                && asked.is_none()
            {
                asked = Some(Instant::now());
                cancel.cancel();
            }
            events.push(event);
        },
    );
    let took = asked.expect("the cancel").elapsed();
    assert!(matches!(ready, Err(SetupError::Cancelled)), "{ready:?}");
    assert!(took < Duration::from_secs(1), "{took:?}");

    let ready = prepare_with(
        &fetch::Conduct::through(stalling.door),
        &fixture.data,
        &stalled,
        &Cancel::default(),
        &mut |_| {},
    );
    assert!(ready.is_ok(), "{ready:?}");
    let larp_starts: Vec<usize> = stalling
        .requests()
        .iter()
        .filter(|request| request.path == larp_path)
        .map(|request| request.from.unwrap_or(0))
        .collect();
    assert!(
        larp_starts.first() == Some(&0) && larp_starts.last().is_some_and(|&from| from > 0),
        "{larp_starts:?}"
    );
}

#[test]
fn no_connection_a_wrong_file_and_a_full_disk_each_have_their_reason() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let closed = SocketAddr::from(([127, 0, 0, 1], 1));
    let mut nowhere = files.clone();
    larp_mut(&mut nowhere).addresses = vec![format!("http://{closed}/larp")];
    nowhere.sdl3.addresses = vec![format!("http://{closed}/sdl3")];
    let (offline, _) = fixture.prepare_with(closed, &nowhere, &Cancel::default());
    let Err(SetupError::Offline { missing, source }) = offline else {
        panic!("{offline:?}")
    };
    assert_eq!(
        missing,
        files.larp.as_ref().expect("the official larp").size + files.sdl3.size
    );
    assert!(
        matches!(&source, FetchError::NoConnection { address, .. } if address.contains("127.0.0.1:1")),
        "{source:?}"
    );

    let mut unlike = files.clone();
    larp_mut(&mut unlike).sha256 = sha256(b"another file");
    let (wrong, _) = fixture.prepare(&unlike);
    assert!(
        matches!(
            wrong,
            Err(SetupError::Fetch {
                part: Part::Larp,
                source: FetchError::WrongSha256 { .. },
                ..
            })
        ),
        "{wrong:?}"
    );

    let mut huge = files;
    larp_mut(&mut huge).unpacked_size = u64::MAX / 4;
    let (full, _) = fixture.prepare(&huge);
    let Err(SetupError::Fetch {
        part: Part::Larp,
        source: FetchError::NoSpace { missing, .. },
        ..
    }) = full
    else {
        panic!("{full:?}")
    };
    assert!(missing > 0);
}

// ---- Signed-list builds on Windows: WB-1 to WB-7 ----

const BUILT_IN: &str = include_str!("../../../src/engine/list/built-in.json");
/// Any well-formed key: a list read as the built-in one is not checked against it.
const LIST_KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
const FAST_REPO: &str = "https://forge.example/maker/fast";
/// The list's address for its Direct3D 12 package: an `https://` address, as the list takes, that
/// serves nothing here; each test hands its own server to the chosen `Files` instead.
const DIRECT3D_LIST_ADDRESS: &str = "https://forge.example/direct3d";

/// A card of `maker` that has everything the game asks for.
fn card(maker: Maker) -> Card {
    Card {
        name: "A graphics card".to_owned(),
        maker,
        kind: CardKind::Own,
        video_memory: 16 << 30,
        driver: Driver {
            id: DriverId::Other,
            name: "a driver".to_owned(),
            version: "1".to_owned(),
            number: [1, 0, 0],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: None,
    }
}

fn build_json(
    id: &str,
    name: &str,
    repository: &str,
    executable: &str,
    systems: &[&str],
    makers: &[&str],
) -> Value {
    json!({
        "id": id,
        "name": name,
        "line": "A build of the test's own.",
        "repository": repository,
        "executable": executable,
        "systems": systems,
        "makers": makers,
    })
}

/// The built-in list with these `builds`, asking no host.
fn updates_with(folder: &Path, builds: Value) -> Updates {
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["builds"] = builds;
    let lists = Lists::open_from(folder, LIST_KEY, &list.to_string()).expect("the test list");
    Updates::start(lists, folder, None, false, |_| {}).expect("the update thread")
}

/// The built-in list with a `direct3d` component serving `package`, when it names one, and these
/// `builds`, asking no host.
fn updates_with_direct3d(folder: &Path, package: Option<&Package>, builds: Value) -> Updates {
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    if let Some(package) = package {
        list["direct3d"] = json!({
            "version": package.version,
            "files": [{
                "addresses": [DIRECT3D_LIST_ADDRESS],
                "size": package.size,
                "sha256": package.sha256.to_string(),
                "kind": "zip",
            }],
        });
    }
    list["builds"] = builds;
    let lists = Lists::open_from(folder, LIST_KEY, &list.to_string()).expect("the test list");
    Updates::start(lists, folder, None, false, |_| {}).expect("the update thread")
}

/// Hands `fixture`'s server to the Direct3D 12 package of `files`, when the list names one: the
/// list's own address is an `https://` one nobody serves here.
fn serve_direct3d(fixture: &Fixture, files: &mut Files) {
    let Some(package) = files.direct3d.as_mut() else {
        return;
    };
    package.addresses = vec![
        fixture
            .server
            .address(&format!("{}-{}", package.name, package.version)),
    ];
}

/// A Direct3D 12 package as the list's zip holds it: the two files used and one more.
fn direct3d_archive(core: &str, license: &str) -> Vec<u8> {
    zip_of(&[
        ("build/native/bin/x64/D3D12Core.dll", core),
        ("LICENSE.txt", license),
        ("build/native/bin/x64/other.dll", "other"),
    ])
}

/// A build entry asking for Direct3D 12 whose program is `executable`.
fn direct3d_build(executable: &str) -> Value {
    let mut entry = build_json("fast", "Fast", FAST_REPO, executable, &["windows"], &[]);
    entry["direct3d"] = json!("620");
    entry
}

/// A build release like the probe's, with no `D3D12` folder of its own.
fn no_d3d12_archive(executable: &str) -> Vec<(String, Vec<u8>)> {
    let parent = Path::new(executable)
        .parent()
        .unwrap_or_else(|| Path::new(""));
    let prefix = if parent.as_os_str().is_empty() {
        String::new()
    } else {
        format!("{}/", parent.display())
    };
    vec![
        (executable.to_owned(), probe()),
        (format!("{prefix}shader-replace/a.bin"), b"shader".to_vec()),
        (format!("{prefix}dlss/nvngx_dlss.dll"), b"dlss".to_vec()),
        (
            format!("{prefix}fsr/amd_fidelityfx_loader_dx12.dll"),
            b"fsr".to_vec(),
        ),
        ("note.txt".to_owned(), b"read me".to_vec()),
    ]
}

/// The settings that chose `build` after the warning's yes.
fn chosen_settings(build: &crate::engine::list::Build) -> Settings {
    let mut settings = Settings::default();
    settings.build = Some(build.id.clone());
    settings
        .warned_sources
        .insert(build.id.clone(), Source::of(build));
    settings
}

fn listed(updates: &Updates, id: &str) -> crate::engine::list::Build {
    updates
        .with_lists(|lists| {
            lists
                .current()
                .builds
                .iter()
                .find(|build| build.id == id)
                .cloned()
        })
        .expect("the listed build")
}

/// A zip of `entries`, each a name and its bytes.
fn zip_bytes(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        archive
            .start_file(name.as_str(), SimpleFileOptions::default())
            .expect("start a file");
        archive.write_all(bytes).expect("pack a file");
    }
    archive.finish().expect("end the archive").into_inner()
}

fn release_of(
    build: &crate::engine::list::Build,
    version: &str,
    published: u64,
    server: &Server,
    archive: &[u8],
) -> Release {
    Release {
        version: version.to_owned(),
        published,
        fraction: String::new(),
        asset: "fast.zip".to_owned(),
        size: archive.len() as u64,
        source: Source::of(build).key(),
        download: Download::Single(server.address("fast.zip")),
        sums: None,
        archive: Archive::Zip,
    }
}

/// Installs `entries` as `build`'s `version` from a server of its own.
fn install_entries(
    data: &Path,
    build: &crate::engine::list::Build,
    version: &str,
    published: u64,
    entries: &[(String, Vec<u8>)],
) -> Installed {
    let archive = zip_bytes(entries);
    let server = Server::of(&archive);
    let release = release_of(build, version, published, &server, &archive);
    builds::install_with(
        &Conduct::through(server.door),
        data,
        build,
        &release,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install the build")
}

/// The stand-in for larp's program, built once for this test process.
fn probe() -> Vec<u8> {
    static PROBE: OnceLock<Vec<u8>> = OnceLock::new();
    PROBE
        .get_or_init(|| {
            let program = std::env::current_exe().expect("the test program");
            let build = program.ancestors().nth(2).expect("the build folder");
            let folder = build
                .join("tmp")
                .join(format!("windows-probe-{}", std::process::id()));
            fs::create_dir_all(&folder).expect("make the probe's folder");
            let out = folder.join("probe.exe");
            let source =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/launch/windows_probe.rs");
            let status = Command::new("rustc")
                .args(["--edition", "2024", "-o"])
                .arg(&out)
                .arg(source)
                .status()
                .expect("start rustc");
            assert!(status.success(), "rustc: {status}");
            fs::read(&out).expect("read the probe")
        })
        .clone()
}

/// A build archive whose program is the probe, at `executable` (at the top or in a folder) inside
/// a wrapper folder `wrapper` when it is not empty. Beside the program lie the model folders the
/// start names and the release keeps a `D3D12` folder.
fn probe_archive(wrapper: &str, executable: &str) -> Vec<(String, Vec<u8>)> {
    let prefix = if wrapper.is_empty() {
        String::new()
    } else {
        format!("{wrapper}/")
    };
    let parent = Path::new(executable)
        .parent()
        .unwrap_or_else(|| Path::new(""));
    let beside = |name: &str| {
        if parent.as_os_str().is_empty() {
            format!("{prefix}{name}")
        } else {
            format!("{prefix}{}/{name}", parent.display())
        }
    };
    vec![
        (format!("{prefix}{executable}"), probe()),
        (beside("shader-replace/a.bin"), b"shader".to_vec()),
        (beside("dlss/nvngx_dlss.dll"), b"dlss".to_vec()),
        (
            beside("fsr/amd_fidelityfx_loader_dx12.dll"),
            b"fsr".to_vec(),
        ),
        (beside("D3D12/D3D12Core.dll"), b"core".to_vec()),
        (format!("{prefix}note.txt"), b"read me".to_vec()),
    ]
}

/// The files a start of a build uses: `installed` in larp's place, and sdl3 served by `fixture`.
fn build_files(fixture: &Fixture, installed: Installed) -> Files {
    let sdl3 = fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"]));
    let larp = Some(fixture.package(LARP_PACKAGE, "v1.3.1", zip(&COMPLETE)));
    Files {
        larp,
        build: Some(installed),
        maker: Some(CardMaker::Nvidia),
        sdl3,
        direct3d: None,
    }
}

/// The key of a source as it appears in a folder name on Windows.
fn key16(build: &crate::engine::list::Build) -> String {
    Source::of(build).key().to_string()[..16].to_owned()
}

fn short_maker(build: &crate::engine::list::Build) -> PathBuf {
    PathBuf::from(format!("maker-{}", key16(build)))
}

fn prepared_of(data: &Path, build: &crate::engine::list::Build, version: &str) -> PathBuf {
    data.join("tools/.setup/makers")
        .join(key16(build))
        .join(version)
}

fn game_exe(root: &Path) -> PathBuf {
    let game = root.join("game-folder");
    fs::create_dir_all(&game).expect("make the game folder");
    let exe = game.join("game.exe");
    fs::write(&exe, b"MZ").expect("write the game's exe");
    exe
}

/// Runs the start's program, the probe, to its end and gives its log.
fn run_start(start: &launch::Start) -> String {
    fs::create_dir_all(start.log.parent().expect("the log's folder")).expect("make the logs");
    fs::create_dir_all(&start.data_folder).expect("make the data folder");
    let game = launch::start(start).expect("the probe starts");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !game.has_ended() {
        assert!(Instant::now() < deadline, "the probe never ended");
        thread::sleep(Duration::from_millis(20));
    }
    let outcome = game.wait();
    fs::read_to_string(&outcome.log).unwrap_or_default()
}

fn plan_of<'a>(ready: &'a Ready, data: &'a Path, exe: &'a Path, log: &'a Path) -> launch::Start {
    let settings = Settings::default();
    launch::plan(&launch::Inputs {
        settings: &settings,
        preset: &[],
        ready,
        exe,
        data_folder: data,
        log,
        build: None,
    })
    .expect("the launch plan")
}

/// WB-1: a Windows entry is offered for Windows alone, its system and its cards.
#[test]
fn a_windows_list_entry_is_chosen_for_windows_system_and_card_alone() {
    let folder = TempDir::with_prefix("builds-wb1-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let list = json!([
        build_json("fast", "Fast", FAST_REPO, "bin/run.exe", &["windows"], &[]),
        build_json(
            "lin",
            "Linux only",
            "https://forge.example/maker/lin",
            "bin/run.exe",
            &["linux"],
            &[],
        ),
        build_json(
            "amdwin",
            "AMD only",
            "https://forge.example/maker/amd",
            "bin/run.exe",
            &["windows"],
            &["amd"],
        ),
    ]);
    let updates = updates_with(&folder.path().join("config"), list);
    let fast = listed(&updates, "fast");
    let amdwin = listed(&updates, "amdwin");
    let exe = vec![("bin/run.exe".to_owned(), b"run".to_vec())];
    install_entries(&data, &fast, "v1", 1, &exe);
    install_entries(&data, &amdwin, "v1", 1, &exe);

    let choose = |id: &str, maker: Option<Maker>| {
        let build = listed(&updates, id);
        let mut settings = Settings::default();
        settings.build = Some(id.to_owned());
        settings
            .warned_sources
            .insert(id.to_owned(), Source::of(&build));
        let card = maker.map(card);
        Files::for_start_chosen(&updates, card.as_ref(), &settings, &data)
            .map(|files| files.build.map(|installed| installed.id))
    };
    assert_eq!(
        choose("fast", Some(Maker::Nvidia)),
        Ok(Some("fast".to_owned()))
    );
    assert_eq!(
        choose("fast", Some(Maker::Amd)),
        Ok(Some("fast".to_owned()))
    );
    assert_eq!(choose("fast", None), Ok(Some("fast".to_owned())));
    assert_eq!(
        choose("amdwin", Some(Maker::Amd)),
        Ok(Some("amdwin".to_owned()))
    );
    assert_eq!(
        choose("amdwin", Some(Maker::Nvidia)),
        Err(FilesError::BuildNotForCard {
            name: "AMD only".to_owned(),
            cards: builds::OtherCards::Of(vec![CardMaker::Amd]),
        })
    );
    assert_eq!(
        choose("lin", Some(Maker::Nvidia)),
        Err(FilesError::BuildNotForSystem {
            name: "Linux only".to_owned(),
            systems: vec![System::Linux],
        })
    );
}

/// WB-3: without the yes to the warning nothing starts, and a changed repository, executable or
/// series asks again.
#[test]
fn a_build_starts_only_after_the_yes_to_the_warning_of_its_source() {
    let folder = TempDir::with_prefix("builds-wb3-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let list = json!([build_json(
        "fast",
        "Fast",
        FAST_REPO,
        "bin/run.exe",
        &["windows"],
        &[]
    )]);
    let updates = updates_with(&folder.path().join("config"), list.clone());
    let fast = listed(&updates, "fast");
    install_entries(
        &data,
        &fast,
        "v1",
        1,
        &[("bin/run.exe".to_owned(), b"run".to_vec())],
    );
    let mut settings = Settings::default();
    settings.build = Some("fast".to_owned());
    // No yes yet: the build cannot start.
    assert_eq!(
        Files::for_start_chosen(&updates, Some(&card(Maker::Nvidia)), &settings, &data)
            .map(|files| files.build),
        Err(FilesError::BuildNotInstalled {
            id: "fast".to_owned(),
            name: Some("Fast".to_owned()),
        })
    );
    // Confirm the source: it starts.
    settings
        .warned_sources
        .insert("fast".to_owned(), Source::of(&fast));
    assert_eq!(
        Files::for_start_chosen(&updates, Some(&card(Maker::Nvidia)), &settings, &data)
            .expect("the confirmed build")
            .build
            .map(|installed| installed.id),
        Some("fast".to_owned())
    );
    // A new repository, executable or series tag selector is another source: its question comes
    // again for each.
    for (repository, executable, series) in [
        ("https://forge.example/maker/fast-2", "bin/run.exe", None),
        (FAST_REPO, "bin/other.exe", None),
        (FAST_REPO, "bin/run.exe", Some("series-")),
    ] {
        let mut changed = list.clone();
        changed[0]["repository"] = json!(repository);
        changed[0]["executable"] = json!(executable);
        if let Some(series) = series {
            changed[0]["tag_prefix"] = json!(series);
        }
        // The list must offer the same executable's install; only the source the warning was
        // given for changes here.
        let updates = updates_with(&folder.path().join("config-changed"), changed);
        assert_eq!(
            Files::for_start_chosen(&updates, Some(&card(Maker::Nvidia)), &settings, &data)
                .map(|files| files.build),
            Err(FilesError::BuildNotInstalled {
                id: "fast".to_owned(),
                name: Some("Fast".to_owned()),
            }),
            "{repository} {executable} {series:?}"
        );
    }
}

/// WB-2: a build at each layout is installed, prepared with hard links or copies and the list's
/// `SDL3.dll` beside its program, and started, Stop ending it and a second start refused.
#[test]
fn a_build_at_each_layout_is_installed_prepared_and_started() {
    let layouts = [
        ("flat top", "", "run.exe"),
        ("flat bin", "", "bin/run.exe"),
        ("wrapper top", "Fast", "run.exe"),
        ("wrapper bin", "Fast", "bin/run.exe"),
    ];
    for (what, wrapper, executable) in layouts {
        let folder = TempDir::with_prefix("builds-wb2-").expect("a folder");
        let data = folder.path().join("data");
        fs::create_dir_all(&data).expect("make the data folder");
        let updates = updates_with(
            &folder.path().join("config"),
            json!([build_json(
                "fast",
                "Fast",
                FAST_REPO,
                executable,
                &["windows"],
                &[]
            )]),
        );
        let build = listed(&updates, "fast");
        let installed =
            install_entries(&data, &build, "v1", 1, &probe_archive(wrapper, executable));
        let release_root = installed.root.clone();
        let fixture = Fixture::new();
        let files = build_files(&fixture, installed);
        let mut events = Vec::new();
        let ready = prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &files,
            &Cancel::default(),
            &mut |event| events.push(event),
        )
        .unwrap_or_else(|error| panic!("{what}: {error}"));
        let prepared = prepared_of(&data, &build, "v1");
        assert_eq!(ready.larp, prepared, "{what}");
        assert_eq!(ready.larp_exe, prepared.join(executable), "{what}");
        assert_eq!(ready.saves, data.join("game/data"), "{what}");
        assert_eq!(
            ready.caches,
            data.join("game/cache/build-66617374-windows"),
            "{what}"
        );
        assert!(!ready.official, "{what}");
        let built = listing(&prepared);
        let parent = Path::new(executable)
            .parent()
            .unwrap_or_else(|| Path::new(""));
        let beside = |name: &str| {
            if parent.as_os_str().is_empty() {
                name.to_owned()
            } else {
                format!("bin/{name}")
            }
        };
        let mut expected: Vec<(String, bool)> = vec![
            (".sixstar-prepared".to_owned(), false),
            ("note.txt".to_owned(), false),
        ];
        if !parent.as_os_str().is_empty() {
            expected.push(("bin".to_owned(), true));
        }
        for (folder, file) in [
            ("D3D12", "D3D12/D3D12Core.dll"),
            ("dlss", "dlss/nvngx_dlss.dll"),
            ("fsr", "fsr/amd_fidelityfx_loader_dx12.dll"),
            ("shader-replace", "shader-replace/a.bin"),
        ] {
            expected.push((beside(folder), true));
            expected.push((beside(file), false));
        }
        expected.push((executable.to_owned(), false));
        expected.push((beside("SDL3.dll"), false));
        expected.sort();
        assert_eq!(built, expected, "{what}: {built:?}");
        assert_eq!(
            fs::read(prepared.join(executable)).expect("the probe"),
            probe(),
            "{what}"
        );
        assert_eq!(
            fs::read(prepared.join(beside("SDL3.dll"))).expect("SDL3.dll"),
            b"SDL3.dll",
            "{what}"
        );
        // The installed release keeps every byte it had.
        assert_eq!(
            fs::read(release_root.join(executable)).expect("the release's program"),
            probe(),
            "{what}"
        );
        let Some(Event::Plan(plan)) = events.first() else {
            panic!("{what}: no plan first")
        };
        assert_eq!(
            plan.iter().map(|planned| planned.part).collect::<Vec<_>>(),
            [Part::Build, Part::ControllerSupport],
            "{what}"
        );
        assert_eq!(plan[0].download, 0, "{what}");
        assert!(
            events.contains(&Event::Preparing { part: Part::Build }),
            "{what}: {events:?}"
        );
        assert!(
            events.contains(&Event::Done { part: Part::Build }),
            "{what}: {events:?}"
        );
        // Preparing again downloads nothing and keeps what a person put there.
        let log_copy = prepared.join("logs/play.log");
        fs::create_dir_all(log_copy.parent().expect("the logs")).expect("make the logs");
        fs::write(&log_copy, "a run").expect("write a copy of the log");
        let again = prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &files,
            &Cancel::default(),
            &mut |_| {},
        )
        .expect("the second setup");
        assert_eq!(again, ready, "{what}");
        assert_eq!(
            fs::read_to_string(&log_copy).expect("the person's log"),
            "a run",
            "{what}"
        );

        let exe = game_exe(folder.path());
        let log = data.join("logs/run.log");
        let start = plan_of(&ready, &data, &exe, &log);
        assert_eq!(start.program, ready.larp_exe, "{what}");
        assert_eq!(start.folder, prepared, "{what}");
        assert_eq!(
            start.arguments,
            [
                std::ffi::OsString::from("run"),
                exe.clone().into_os_string(),
                std::ffi::OsString::from("--execute"),
            ],
            "{what}"
        );
        let var = |name: &str| {
            start
                .variables
                .get(&std::ffi::OsString::from(name))
                .and_then(|value| value.to_str())
                .map(str::to_owned)
        };
        assert_eq!(
            var("LARP_DATA_DIR"),
            Some(ready.saves.display().to_string()),
            "{what}"
        );
        assert_eq!(
            var("LARP_CACHE_DIR"),
            Some(ready.caches.display().to_string()),
            "{what}"
        );
        for (name, folder) in [
            ("LARP_SHADER_REPLACE", "shader-replace"),
            ("LARP_DLSS_PATH", "dlss"),
            ("LARP_FSR_PATH", "fsr"),
        ] {
            assert_eq!(
                var(name),
                Some(
                    Path::new(ready.larp_exe.parent().expect("the program's folder"))
                        .join(folder)
                        .display()
                        .to_string()
                ),
                "{what}: {name}"
            );
        }
        assert_eq!(var("LARP_TRAINER"), Some("1".to_owned()), "{what}");
        assert_eq!(var("LARP_D3D12_DRED"), None, "{what}");

        // A build's own card maker asks for no official package variable; the official larp's
        // Intel switch stays with it.
        let mut build_ready = ready;
        build_ready.maker = Some(CardMaker::Intel);
        let start_intel = plan_of(&build_ready, &data, &exe, &log);
        assert_eq!(
            start_intel
                .variables
                .get(&std::ffi::OsString::from("LARP_D3D12_DRED")),
            None,
            "{what}"
        );

        let said = run_start(&start);
        assert!(said.contains("probe started"), "{what}: {said}");
        assert!(
            said.contains(&format!("argument {}", exe.display())),
            "{what}: {said}"
        );
        assert_eq!(
            crate::engine::saves::Build::chosen(&files, &updates),
            crate::engine::saves::Build {
                id: Some("fast".to_owned()),
                name: "Fast".to_owned(),
                version: "v1".to_owned(),
                repository: None,
            },
            "{what}: the log names the build"
        );
    }
}

/// Stop ends a build's probe and a second start is refused.
#[test]
fn a_builds_start_stops_and_refuses_a_second_start() {
    let folder = TempDir::with_prefix("builds-wb2-stop-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &folder.path().join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let installed = install_entries(&data, &build, "v1", 1, &probe_archive("", "run.exe"));
    let fixture = Fixture::new();
    let files = build_files(&fixture, installed);
    let ready = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare the build");
    let exe = game_exe(folder.path());
    let sleep = exe.with_file_name("game sleep.exe");
    fs::write(&sleep, b"MZ").expect("write the sleeping game");
    let log = data.join("logs/run.log");
    fs::create_dir_all(log.parent().expect("the logs")).expect("make the logs");
    let start = plan_of(&ready, &data, &sleep, &log);
    let game = launch::start(&start).expect("the probe starts");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("probe started")
    {
        assert!(Instant::now() < deadline, "the probe never started");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(launch::is_running(&data).expect("the game lock"));
    assert!(matches!(
        launch::start(&start),
        Err(launch::StartError::AlreadyRunning)
    ));
    game.stop().expect("stop the build");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !game.has_ended() {
        assert!(Instant::now() < deadline, "the build's probe still runs");
        thread::sleep(Duration::from_millis(20));
    }
    let outcome = game.wait();
    assert_eq!(
        outcome.ending.verdict,
        crate::engine::watch::Verdict::Stopped
    );
    assert!(!launch::is_running(&data).expect("the game lock"));
    let copied = outcome
        .larp_log
        .expect("the copy of the log in the build's folder");
    assert!(copied.starts_with(&ready.larp), "{}", copied.display());
}

/// WB-4: an update that is cancelled, or one whose file another program holds open, leaves the
/// version before whole and starting; one held for a moment is waited for.
#[test]
fn an_update_that_fails_or_finds_a_file_held_keeps_the_old_build_starting() {
    let folder = TempDir::with_prefix("builds-wb4-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &folder.path().join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let v1 = install_entries(&data, &build, "v1", 1, &probe_archive("", "run.exe"));
    let fixture = Fixture::new();
    let mut files = build_files(&fixture, v1);
    let old = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare v1");
    let exe = game_exe(folder.path());
    let log = data.join("logs/run.log");
    // Every start plans afresh: the first writes the game's settings, which an earlier plan
    // would no longer find as it read them.
    let old_start = || plan_of(&old, &data, &exe, &log);
    // The old build starts before any update.
    assert!(run_start(&old_start()).contains("probe started"));
    let old_exe = old.larp_exe.clone();

    // A cancelled update leaves the old version and its prepared folder whole.
    let v2_archive = zip_bytes(&probe_archive("", "run.exe"));
    let server = Server::of(&v2_archive);
    let v2 = release_of(&build, "v2", 2, &server, &v2_archive);
    let cancel = Cancel::default();
    let stopped = builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &v2,
        &cancel,
        &mut |progress| {
            if progress.step == crate::engine::fetch::Step::Downloading && progress.done > 0 {
                cancel.cancel();
            }
        },
    );
    assert!(
        matches!(stopped, Err(builds::InstallError::Cancelled)),
        "{stopped:?}"
    );
    assert_eq!(
        builds::installed(&data, &build).map(|found| found.version),
        Some("v1".to_owned())
    );
    assert_eq!(fs::read(&old_exe).expect("the old program"), probe());
    assert!(run_start(&old_start()).contains("probe started"));

    // A file another program holds open: the record itself.
    let record = data
        .join("tools")
        .join(short_maker(&build))
        .join(".installed.json");
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&record)
        .expect("hold the record open");
    // The wait lasts about a second (while_in_use's patience), hence this test's length.
    let refused = builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &v2,
        &Cancel::default(),
        &mut |_| {},
    );
    assert!(
        matches!(&refused, Err(builds::InstallError::InUse { .. })),
        "{refused:?}"
    );
    assert!(refused.unwrap_err().to_string().contains("in use"));
    // The same hold makes the record unreadable rather than absent: Play and REMOVE name the
    // file in use, and the build still counts as installed.
    let mut chosen = Settings::default();
    chosen.build = Some("fast".to_owned());
    chosen
        .warned_sources
        .insert("fast".to_owned(), Source::of(&build));
    assert!(
        matches!(
            Files::for_start_chosen(&updates, Some(&card(Maker::Nvidia)), &chosen, &data),
            Err(FilesError::InUse { .. })
        ),
        "Play names the file in use"
    );
    assert!(matches!(
        builds::installed_state(&data, &build),
        Err(builds::UnreadableInstalled::InUse { .. })
    ));
    assert!(
        matches!(
            builds::remove_in(&data, &build),
            Err(builds::InstallError::InUse { .. })
        ),
        "REMOVE names the file in use"
    );
    drop(held);
    assert_eq!(
        builds::installed(&data, &build).map(|found| found.version),
        Some("v1".to_owned())
    );
    fs::read(&old_exe).expect("the old prepared program stays");
    assert!(run_start(&old_start()).contains("probe started"));

    // A copy of the log held inside the old prepared folder: the update waits, and stays refused
    // before anything changes while the copy is open.
    let log_copy = old.larp.join("logs/play.log");
    fs::create_dir_all(log_copy.parent().expect("the logs")).expect("make the logs");
    fs::write(&log_copy, "a copy").expect("write the copy");
    let copy = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&log_copy)
        .expect("hold the copy open");
    let refused = builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &v2,
        &Cancel::default(),
        &mut |_| {},
    );
    assert!(
        matches!(&refused, Err(builds::InstallError::InUse { .. })),
        "{refused:?}"
    );
    drop(copy);
    assert_eq!(
        builds::installed(&data, &build).map(|found| found.version),
        Some("v1".to_owned())
    );
    fs::read(&old_exe).expect("the old prepared program stays");
    assert!(run_start(&old_start()).contains("probe started"));
    fs::remove_file(&log_copy).expect("remove the copy");

    // Held for a moment: the update waits it out and lands.
    let record = data
        .join("tools")
        .join(short_maker(&build))
        .join(".installed.json");
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&record)
        .expect("hold the record open");
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        drop(held);
    });
    let installed = builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &v2,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the update waits for the held file");
    releaser.join().expect("the releaser");
    assert_eq!(installed.version, "v2");
    files.build = Some(installed);
    let new = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare v2");
    assert_ne!(new.larp, old.larp);
    let new_start = plan_of(&new, &data, &exe, &log);
    assert!(run_start(&new_start).contains("probe started"));
}

/// An update waits out a file another program holds for a moment inside the old prepared
/// folder, as it waits for the record, and then lands.
#[test]
fn an_update_waits_for_a_file_held_for_a_moment_in_the_prepared_folder() {
    let folder = TempDir::with_prefix("builds-moment-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &folder.path().join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let v1 = install_entries(&data, &build, "v1", 1, &probe_archive("", "run.exe"));
    let fixture = Fixture::new();
    let files = build_files(&fixture, v1);
    let ready = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare v1");
    let log_copy = ready.larp.join("logs/mine.log");
    fs::create_dir_all(log_copy.parent().expect("the logs")).expect("make the logs");
    fs::write(&log_copy, "a copy").expect("write the copy");
    let copy = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&log_copy)
        .expect("hold the copy open");
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        drop(copy);
    });
    let v2_archive = zip_bytes(&probe_archive("", "run.exe"));
    let server = Server::of(&v2_archive);
    let v2 = release_of(&build, "v2", 2, &server, &v2_archive);
    // The wait lasts only while the copy is held, hence this test's length.
    let updated = builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &v2,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the update waits for the held prepared file");
    releaser.join().expect("the releaser");
    assert_eq!(updated.version, "v2");
    assert_eq!(
        fs::read_to_string(&log_copy).expect("the person's log stays"),
        "a copy"
    );
}

/// WB-5: the official larp's folder, record and cache keep every byte after a build is installed,
/// prepared, started, updated and removed.
#[test]
fn the_official_larps_folder_record_and_cache_stay_unchanged() {
    let fixture = Fixture::new();
    let data = fixture.data.clone();
    let root = data.parent().expect("the fixture's folder").to_owned();
    let official = fixture.files("v1", &COMPLETE);
    let official_ready = fixture
        .prepare(&official)
        .0
        .expect("prepare the official larp");
    assert!(official_ready.official);
    let cache_file = official_ready.caches.join("official.bin");
    fs::write(&cache_file, "an official cache").expect("write into the official cache");
    let packages = data.join("tools").join(LARP_PACKAGE);
    let official_packages = (contents(&packages), listing(&packages));
    let official_prepared = (
        contents(&official_ready.larp),
        listing(&official_ready.larp),
    );
    let official_cache = (
        contents(&official_ready.caches),
        listing(&official_ready.caches),
    );

    let updates = updates_with(
        &root.join("builds-config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let v1 = install_entries(&data, &build, "v1", 1, &probe_archive("", "run.exe"));
    let files = build_files(&fixture, v1);
    let ready = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare the build");
    let exe = game_exe(&root);
    let log = data.join("logs/run.log");
    let start = plan_of(&ready, &data, &exe, &log);
    assert!(run_start(&start).contains("probe started"));
    let v2_archive = zip_bytes(&probe_archive("", "run.exe"));
    let server = Server::of(&v2_archive);
    let v2 = release_of(&build, "v2", 2, &server, &v2_archive);
    let updated = builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &v2,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("update the build");
    let mut files = files;
    files.build = Some(updated);
    let ready = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare the updated build");
    let start = plan_of(&ready, &data, &exe, &log);
    assert!(run_start(&start).contains("probe started"));
    builds::remove_in(&data, &build).expect("remove the build");
    assert!(!data.join("tools").join(short_maker(&build)).exists());
    assert!(
        !data
            .join("tools/.setup/makers")
            .join(key16(&build))
            .exists()
    );

    assert_eq!((contents(&packages), listing(&packages)), official_packages);
    assert_eq!(
        (
            contents(&official_ready.larp),
            listing(&official_ready.larp)
        ),
        official_prepared
    );
    assert_eq!(
        (
            contents(&official_ready.caches),
            listing(&official_ready.caches)
        ),
        official_cache
    );
    assert_eq!(
        fs::read(&cache_file).expect("the official cache file"),
        b"an official cache"
    );
    // The official start still names its own folder and cache.
    let official_files = fixture.files("v1", &COMPLETE);
    let again = fixture
        .prepare(&official_files)
        .0
        .expect("prepare the official larp again");
    assert_eq!(again, official_ready);
}

/// A chosen build needs no official larp for its card: a card the list names none for still
/// chooses, prepares and starts it.
#[test]
fn a_chosen_build_is_prepared_and_started_with_no_larp_for_its_card() {
    let folder = TempDir::with_prefix("builds-nolark-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &folder.path().join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let installed = install_entries(&data, &build, "v1", 1, &probe_archive("", "run.exe"));
    let mut settings = Settings::default();
    settings.build = Some("fast".to_owned());
    settings
        .warned_sources
        .insert("fast".to_owned(), Source::of(&build));
    let mut files = Files::for_start_chosen(&updates, None, &settings, &data)
        .expect("the chosen build needs no larp for the card");
    assert_eq!(files.build, Some(installed));
    assert!(files.larp.is_none());
    assert!(files.maker.is_none());
    let fixture = Fixture::new();
    files.sdl3 = fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"]));
    let ready = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare without a larp for the card");
    assert_eq!(ready.larp, prepared_of(&data, &build, "v1"));
    assert_eq!(ready.maker, None);
    assert!(!ready.official);
    let exe = game_exe(folder.path());
    let log = data.join("logs/run.log");
    let start = plan_of(&ready, &data, &exe, &log);
    assert!(run_start(&start).contains("probe started"));
}

/// What a scanner took out of the prepared folder, the program or any other file of the release, is
/// back at the next start, which names it. What a person put there stays, a library in the place of
/// the maker's too.
#[test]
fn a_missing_file_of_a_build_is_back_at_the_next_start_and_a_persons_files_stay() {
    let folder = TempDir::with_prefix("builds-mend-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &folder.path().join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "bin/run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let installed = install_entries(&data, &build, "v1", 1, &probe_archive("", "bin/run.exe"));
    let fixture = Fixture::new();
    let files = build_files(&fixture, installed);
    let ready = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare");
    let prepared = ready.larp;
    let log_copy = prepared.join("logs/play.log");
    fs::create_dir_all(log_copy.parent().expect("the logs")).expect("make the logs");
    fs::write(&log_copy, "a run").expect("write the person's log");
    let note = prepared.join("notes/mine.txt");
    fs::create_dir_all(note.parent().expect("the notes")).expect("make the notes");
    fs::write(&note, "mine").expect("write the person's note");
    let lost = prepared.join("bin/D3D12/D3D12Core.dll");
    fs::remove_file(&lost).expect("take a release file away");
    fs::remove_file(&ready.larp_exe).expect("take the program away");
    let swapped = prepared.join("bin/dlss/nvngx_dlss.dll");
    replace_file(&swapped, b"the person's");
    let again = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the mended setup");
    assert_eq!(again.larp, prepared);
    assert_eq!(
        again.put_back,
        BTreeSet::from(["bin/D3D12/D3D12Core.dll", "bin/run.exe"].map(PathBuf::from))
    );
    assert_eq!(fs::read(&lost).expect("the release file back"), b"core");
    assert_eq!(fs::read(&again.larp_exe).expect("the program"), probe());
    assert_eq!(
        fs::read(&swapped).expect("the person's library"),
        b"the person's"
    );
    assert_eq!(
        fs::read_to_string(&log_copy).expect("the log's copy"),
        "a run"
    );
    assert_eq!(
        fs::read_to_string(&note).expect("the person's note"),
        "mine"
    );
    let exe = game_exe(folder.path());
    let start = plan_of(&again, &data, &exe, &data.join("logs/run.log"));
    assert!(run_start(&start).contains("probe started"));
}

/// A person's own files in the build's release and in its prepared folder outlive an update
/// and a removal, as they do on Linux.
#[test]
fn a_persons_files_in_a_build_outlive_an_update_and_a_removal() {
    let folder = TempDir::with_prefix("builds-own-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &folder.path().join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let v1 = install_entries(&data, &build, "v1", 1, &probe_archive("", "run.exe"));
    let fixture = Fixture::new();
    let mut files = build_files(&fixture, v1);
    let ready = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare v1");
    let old_prepared = ready.larp;
    let log_copy = old_prepared.join("logs/mine.log");
    fs::create_dir_all(log_copy.parent().expect("the logs")).expect("make the logs");
    fs::write(&log_copy, "a run").expect("write the person's log");
    let maker = data.join("tools").join(short_maker(&build));
    let own = maker.join("v1/files/bin/mods/own.asi");
    fs::create_dir_all(own.parent().expect("the mods")).expect("make the mods");
    fs::write(&own, "own").expect("write the person's mod");

    let v2_archive = zip_bytes(&probe_archive("", "run.exe"));
    let server = Server::of(&v2_archive);
    let v2 = release_of(&build, "v2", 2, &server, &v2_archive);
    let updated = builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &v2,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("update to v2");
    assert_eq!(updated.version, "v2");
    // The old prepared folder keeps the person's log and none of the release's files.
    assert_eq!(fs::read_to_string(&log_copy).expect("the log"), "a run");
    assert!(!old_prepared.join("run.exe").exists());
    assert!(!old_prepared.join(".sixstar-prepared").exists());
    // The old release keeps the person's mod and lost the maker's program.
    assert_eq!(fs::read_to_string(&own).expect("the mod"), "own");
    assert!(!maker.join("v1/files/run.exe").exists());

    files.build = Some(updated);
    let new = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare v2");
    assert_eq!(new.larp, prepared_of(&data, &build, "v2"));
    assert_eq!(
        fs::read(new.larp.join("run.exe")).expect("the probe"),
        probe()
    );

    builds::remove_in(&data, &build).expect("remove");
    assert_eq!(builds::installed(&data, &build), None);
    assert!(!new.larp.exists());
    assert_eq!(
        fs::read_to_string(&log_copy).expect("the log stays"),
        "a run"
    );
    assert_eq!(fs::read_to_string(&own).expect("the mod stays"), "own");
    assert!(!old_prepared.join("run.exe").exists());
}

/// A removal that finds a file of the live version held open stays refused with the record and
/// every file as they were, for a normal slot and for `next@<version>` alike.
#[test]
fn a_removal_that_finds_a_file_held_leaves_the_build_whole() {
    for alternate in [false, true] {
        let folder = TempDir::with_prefix("builds-remove-held-").expect("a folder");
        let data = folder.path().join("data");
        fs::create_dir_all(&data).expect("make the data folder");
        let updates = updates_with(
            &folder.path().join("config"),
            json!([build_json(
                "fast",
                "Fast",
                FAST_REPO,
                "run.exe",
                &["windows"],
                &[]
            )]),
        );
        let build = listed(&updates, "fast");
        install_entries(&data, &build, "v1", 1, &probe_archive("", "run.exe"));
        let maker = data.join("tools").join(short_maker(&build));
        if alternate {
            let mut second = probe_archive("", "run.exe");
            second.push(("extra.txt".to_owned(), b"two".to_vec()));
            let alt = install_entries(&data, &build, "v1", 2, &second);
            assert_eq!(alt.version, "v1");
        }
        let slot = if alternate {
            maker.join(".next@v1")
        } else {
            maker.join("v1")
        };
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(slot.join("files/run.exe"))
            .expect("hold the release file");
        // The wait lasts about a second (while_in_use's patience), hence this test's length.
        let refused = builds::remove_in(&data, &build);
        assert!(
            matches!(&refused, Err(builds::InstallError::InUse { .. })),
            "{alternate}: {refused:?}"
        );
        drop(held);
        assert_eq!(
            builds::installed(&data, &build).map(|found| found.version),
            Some("v1".to_owned()),
            "{alternate}"
        );
        assert!(maker.join(".installed.json").is_file(), "{alternate}");
        assert!(slot.join("files/run.exe").is_file(), "{alternate}");
        assert!(slot.join("record.json").is_file(), "{alternate}");
        builds::remove_in(&data, &build).expect("the removal once it is free");
        assert_eq!(builds::installed(&data, &build), None, "{alternate}");
        assert!(!maker.exists(), "{alternate}");
    }
}

/// A kill during an update leaves what the next opening puts back and clears; a kill after a
/// removal's record went leaves what it finishes.
#[test]
fn a_kill_leftover_of_an_update_or_a_removal_is_cleared_at_the_next_opening() {
    let folder = TempDir::with_prefix("builds-kill-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &folder.path().join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let v1 = install_entries(&data, &build, "v1", 1, &probe_archive("", "run.exe"));
    let fixture = Fixture::new();
    let files = build_files(&fixture, v1);
    let ready = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare v1");
    let maker = data.join("tools").join(short_maker(&build));
    let prepared_key = data.join("tools/.setup/makers").join(key16(&build));
    let kept = prepared_key.join(".keeping-v1");
    fs::rename(&ready.larp, &kept).expect("set the prepared folder aside");
    let work = maker.join(".v2.work");
    fs::create_dir_all(work.join("new/files")).expect("make the work");
    fs::write(maker.join(".installed.json.new"), b"{").expect("half a record");
    assert!(builds::recover(&data));
    assert_eq!(ready.larp, prepared_of(&data, &build, "v1"));
    assert!(!kept.exists());
    assert!(!work.exists());
    assert!(!maker.join(".installed.json.new").exists());
    assert_eq!(
        builds::installed(&data, &build).map(|found| found.version),
        Some("v1".to_owned())
    );
    let exe = game_exe(folder.path());
    let start = plan_of(&ready, &data, &exe, &data.join("logs/run.log"));
    assert!(run_start(&start).contains("probe started"));

    let own = maker.join("v1/files/bin/mods/own.asi");
    fs::create_dir_all(own.parent().expect("the mods")).expect("make the mods");
    fs::write(&own, "own").expect("write the person's mod");
    fs::remove_file(maker.join(".installed.json")).expect("take the record away");
    fs::rename(maker.join("v1"), maker.join(".removing-v1")).expect("move the version aside");
    assert!(builds::recover(&data));
    assert_eq!(builds::installed(&data, &build), None);
    assert!(!maker.join(".removing-v1").exists());
    assert!(!maker.join("v1/files/run.exe").exists());
    assert_eq!(fs::read_to_string(&own).expect("the mod stays"), "own");
    assert!(!prepared_key.exists(), "the prepared folder went too");
}

/// Claiming a data folder, as the window and every command do, clears what a kill left.
#[test]
fn opening_the_data_folder_clears_what_a_kill_left() {
    let folder = TempDir::with_prefix("builds-open-").expect("a folder");
    let root = folder.path();
    let (config, data) = (root.join("config"), root.join("data"));
    let game = root.join("game");
    fs::create_dir_all(&game).expect("make the game folder");
    let exe = game.join("game.exe");
    fs::write(&exe, b"MZ").expect("write the game's exe");
    let source: Sha256 = [0xab; 32].into();
    let key = builds::folder_key(source);
    let work = data
        .join("tools")
        .join(format!("maker-{key}"))
        .join(".v1.work");
    fs::create_dir_all(work.join("new/files")).expect("make the work");
    let mut state = State::open(Folders { config, data }).expect("open the folders");
    state.settings_mut().game_folder = Some(game);
    state.settings_mut().game_exe = Some(exe);
    state.judge().expect("judge the data folder");
    assert!(!work.exists(), "the next opening cleared the work");
}

/// WB-6: the longest path of a prepared build, for a user name of 20 characters, a tag of 40
/// characters and larp's deepest folder with a long shader file name, stays below the 260
/// characters of a Windows path: the version's folder name is cut as the checksum digits are.
#[test]
fn the_longest_prepared_build_path_is_under_260_characters() {
    let user = "abcdefghij0123456789";
    assert_eq!(user.chars().count(), 20);
    let source: Sha256 = [0xab; 32].into();
    let tools = PathBuf::from(format!(r"C:\Users\{user}\AppData\Local\sixstar\tools"));
    let version = "v2.0.0-hotfix.1-alpha-beta-20261224-rc01";
    assert_eq!(version.chars().count(), 40);
    let makers = builds::prepared_folder(&tools, source);
    // `bin\shader-replace\nvidia-od\heap-2097152\` is larp's deepest folder; the file name here is
    // 100 characters, longer than its shader files.
    let deepest = format!(
        "bin\\shader-replace\\nvidia-od\\heap-2097152\\{}.compute.dxil",
        "a".repeat(100)
    );
    let longest_relative = deepest.chars().count();
    assert_eq!(longest_relative, 155);
    let name = builds::prepared_name(&makers, version, longest_relative);
    assert_ne!(name, version, "the long tag is cut");
    assert!(
        name.chars().count() <= 14,
        "{} characters for the cut folder name",
        name.chars().count()
    );
    assert!(name.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let prepared = makers.join(&name);
    let longest = prepared.join(&deepest);
    let length = longest.display().to_string().chars().count();
    assert_eq!(
        makers
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::len),
        Some(16)
    );
    let folder =
        crate::engine::builds::folder_name(&listed_build_with_executable("bin/larp.exe"), source)
            .expect("the folder name");
    assert_eq!(folder.len(), "maker-".len() + 16);
    assert!(
        length < 260,
        "{length} characters for {}",
        longest.display()
    );
    // A tag that fits keeps its own name.
    assert_eq!(
        builds::prepared_name(&makers, "V4.8.1", longest_relative),
        "V4.8.1"
    );
    // The program's own place and its SDL3.dll beside it stay under the same limit, from the
    // release folder as it lies on the disk.
    let release = tempfile::tempdir().expect("a release folder");
    let deepest_path = release.path().join(&deepest);
    fs::create_dir_all(deepest_path.parent().expect("the deepest folder")).expect("make it");
    fs::write(&deepest_path, b"shader").expect("write the deep shader");
    fs::create_dir_all(release.path().join("bin")).expect("make bin");
    fs::write(release.path().join("bin/larp.exe"), b"MZ").expect("write the program");
    let built = builds::Installed {
        source,
        sha256: [0xcd; 32].into(),
        id: "fast".to_owned(),
        version: version.to_owned(),
        published: 1,
        fraction: String::new(),
        root: release.path().to_owned(),
        executable: PathBuf::from("bin/larp.exe"),
        damaged: false,
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: crate::engine::list::Engine::Larp,
    };
    let exe = builds::prepared_program(&tools, &built);
    assert_eq!(exe, prepared.join("bin/larp.exe"));
    assert!(exe.display().to_string().chars().count() < 260);
    // The same file once a start moved it out of the release's place.
    let aside = makers
        .join(format!(
            ".kept-1@{}",
            builds::prepared_name(&makers, version, 155)
        ))
        .join(&deepest);
    let length = aside.display().to_string().chars().count();
    assert!(length < 260, "{length} characters for {}", aside.display());
    // The same file while the download is unpacked, and in the version installed anew beside
    // another of its tag.
    let maker = tools.join(folder);
    let name = builds::version_folder(&maker, version);
    for place in [
        format!(".{name}.work\\new\\files"),
        format!(".next@{name}\\files"),
    ] {
        let path = maker.join(place).join(&deepest);
        let length = path.display().to_string().chars().count();
        assert!(length < 260, "{length} characters for {}", path.display());
    }
    assert_eq!(builds::version_folder(&maker, "V4.8.1"), "V4.8.1");
}

/// A build whose tag is cut in the name of its folder is found by the next start, updated and
/// removed like any other.
#[test]
fn a_build_with_a_long_tag_is_installed_updated_and_removed() {
    let folder = TempDir::with_prefix("builds-tag-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let build = listed_build_with_executable("run.exe");
    let maker = data.join("tools").join(short_maker(&build));
    let fixture = Fixture::new();
    for (published, number) in [(1, "1"), (2, "2")] {
        let tag = format!("v{number}-{}", "a".repeat(87));
        assert_eq!(tag.len(), 90);
        let entries = [("run.exe".to_owned(), number.as_bytes().to_vec())];
        install_entries(&data, &build, &tag, published, &entries);
        assert!(!maker.join(&tag).exists(), "the long tag is cut");
        let installed = builds::installed(&data, &build).expect("the installed build");
        assert_eq!(installed.version, tag);
        let ready = prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &build_files(&fixture, installed),
            &Cancel::default(),
            &mut |_| {},
        )
        .expect("prepare the build");
        assert_eq!(
            fs::read_to_string(&ready.larp_exe).expect("the program"),
            number
        );
    }
    builds::remove_in(&data, &build).expect("remove the build");
    assert!(!maker.exists());
    assert!(
        !data
            .join("tools/.setup/makers")
            .join(key16(&build))
            .exists()
    );
}

/// A damaged build is installed anew twice, with no start between and a kill right after each
/// record, which leaves the old version there and the folder prepared from it aside: no opening
/// brings the damaged files back, and the next start takes the new ones.
#[test]
fn a_damaged_build_installed_anew_never_starts_the_damaged_files() {
    let folder = TempDir::with_prefix("builds-damaged-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let build = listed_build_with_executable("run.exe");
    let entries = [("run.exe".to_owned(), b"whole".to_vec())];
    let fixture = Fixture::new();
    let prepared = |installed: Installed| {
        prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &build_files(&fixture, installed),
            &Cancel::default(),
            &mut |_| {},
        )
        .expect("prepare the build")
    };
    let first = install_entries(&data, &build, "v1", 1, &entries);
    let ready = prepared(first);
    let maker = data.join("tools").join(short_maker(&build));
    let makers = data.join("tools/.setup/makers").join(key16(&build));
    for slot in ["v1", ".next@v1"] {
        let version = maker.join(slot);
        // The prepared program is a second name of this file.
        fs::write(version.join("files").join("run.exe"), b"damaged").expect("damage the program");
        assert!(builds::installed(&data, &build).is_some_and(|installed| installed.damaged));

        // The install finds nothing to clear, and what it would clear lies there again afterwards.
        let aside = TempDir::with_prefix_in("aside-", folder.path()).expect("a folder");
        let is_prepared = ready.larp.exists();
        if is_prepared {
            fs::rename(&ready.larp, aside.path().join("prepared")).expect("take it away");
        }
        fs::rename(&version, aside.path().join("version")).expect("take the version away");
        assert!(!install_entries(&data, &build, "v1", 1, &entries).damaged);
        fs::rename(aside.path().join("version"), &version).expect("put the version back");
        if is_prepared {
            fs::create_dir_all(&makers).expect("make the prepared folders");
            fs::rename(aside.path().join("prepared"), makers.join(".keeping-v1"))
                .expect("leave it as a kill does");
        }
        assert!(builds::recover(&data));
        assert!(!version.exists(), "{slot} is cleared");
    }
    let after = prepared(builds::installed(&data, &build).expect("the installed build"));
    assert_eq!(after, ready);
    assert_eq!(
        fs::read_to_string(&after.larp_exe).expect("the program"),
        "whole"
    );
}

/// After a power cut the next start takes a version for whole by its record alone: every file of a
/// build and of a package of the list is flushed while it still lies in the work folder, and what
/// is written into a build's prepared folder before it gets its name.
#[test]
fn every_file_is_flushed_before_its_version_counts() {
    let fixture = Fixture::new();
    let build = listed_build_with_executable("bin/run.exe");
    let entries = [
        ("bin/run.exe".to_owned(), b"run".to_vec()),
        ("note.txt".to_owned(), b"read me".to_vec()),
    ];
    let installed = install_entries(&fixture.data, &build, "v1", 1, &entries);
    prepare_with(
        &Conduct::through(fixture.server.door),
        &fixture.data,
        &build_files(&fixture, installed),
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("prepare the build");
    let tools = fixture.data.join("tools");
    let expected: [(PathBuf, &[&str]); 3] = [
        (
            short_maker(&build),
            &[
                ".v1.work/new/files/bin/run.exe",
                ".v1.work/new/files/note.txt",
                ".v1.work/new/record.json",
            ],
        ),
        (
            PathBuf::from(SDL3_PACKAGE),
            &[".3.work/new/files/SDL3.dll", ".3.work/new/record.json"],
        ),
        (
            Path::new(".setup").join("makers").join(key16(&build)),
            &["v1/.sixstar-prepared.new", "v1/bin/.sixstar-copy.new"],
        ),
    ];
    for (folder, files) in expected {
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        assert_eq!(fetch::flushed::below(&tools.join(folder)), files);
    }
}

/// A build that writes into its own `SDL3.dll` changes neither the package of the signed list nor
/// the official larp's folder.
#[test]
fn a_build_that_writes_into_its_sdl3_dll_changes_no_other() {
    let fixture = Fixture::new();
    let official = fixture
        .prepare(&fixture.files("v1", &COMPLETE))
        .0
        .expect("prepare the official larp");
    let build = listed_build_with_executable("run.exe");
    let entries = [("run.exe".to_owned(), b"run".to_vec())];
    let installed = install_entries(&fixture.data, &build, "v1", 1, &entries);
    let ready = fixture
        .prepare(&build_files(&fixture, installed))
        .0
        .expect("prepare the build");
    fs::write(ready.larp.join("SDL3.dll"), b"changed by the build").expect("write into it");
    for untouched in [
        fixture
            .data
            .join(format!("tools/{SDL3_PACKAGE}/3/files/SDL3.dll")),
        official.larp.join("bin").join("SDL3.dll"),
    ] {
        assert_eq!(
            fs::read_to_string(&untouched).expect("read SDL3.dll"),
            "SDL3.dll",
            "{}",
            untouched.display()
        );
    }
}

/// Windows ignores the case of names: a release that spells its program, that program's folder or
/// its own `SDL3.dll` otherwise than the list starts at the first Play, with the list's `SDL3.dll`.
#[test]
fn a_release_with_names_in_another_case_starts_with_the_lists_sdl3_dll() {
    for (listed, released) in [
        ("bin/run.exe", "bin/Run.exe"),
        ("Bin/run.exe", "bin/run.exe"),
    ] {
        let fixture = Fixture::new();
        let build = listed_build_with_executable(listed);
        let entries = [
            (released.to_owned(), b"run".to_vec()),
            ("bin/sdl3.dll".to_owned(), b"the maker's".to_vec()),
        ];
        let installed = install_entries(&fixture.data, &build, "v1", 1, &entries);
        let ready = fixture
            .prepare(&build_files(&fixture, installed))
            .0
            .unwrap_or_else(|error| panic!("{listed}: {error}"));
        assert_eq!(
            fs::read(&ready.larp_exe).expect("the program"),
            b"run",
            "{listed}"
        );
        assert_eq!(
            fs::read(ready.larp.join("bin").join("SDL3.dll")).expect("SDL3.dll"),
            b"SDL3.dll",
            "{listed}"
        );
    }
}

/// A build starts with the installed program and the list's `SDL3.dll`, whatever replaced or changed
/// either: at the next start, once the list names another `SDL3.dll`, and after REMOVE and INSTALL.
/// The file found there is kept beside the folder, once however often it comes back, and a file of
/// another name stays.
#[test]
fn a_changed_program_or_sdl3_dll_is_set_aside_and_never_starts() {
    for how in ["the next start", "another SDL3.dll", "installed again"] {
        let fixture = Fixture::new();
        let build = listed_build_with_executable("bin/run.exe");
        let entries = [("bin/run.exe".to_owned(), b"run".to_vec())];
        let installed = install_entries(&fixture.data, &build, "v1", 1, &entries);
        let mut files = build_files(&fixture, installed);
        let first = fixture.prepare(&files).0.expect("prepare the build");
        assert_eq!(first.set_aside, BTreeSet::new(), "{how}");
        let prepared = first.larp;
        let change = |program: &[u8]| {
            replace_file(&prepared.join("bin").join("run.exe"), program);
            fs::write(prepared.join("bin").join("SDL3.dll"), b"changed").expect("write into it");
        };
        change(b"another program");
        fs::write(prepared.join("mine.txt"), b"mine").expect("write the person's file");

        let sdl3 = if how == "another SDL3.dll" {
            files.sdl3 = fixture.package(SDL3_PACKAGE, "4", zip_of(&[("SDL3.dll", "the next")]));
            "the next"
        } else {
            "SDL3.dll"
        };
        if how == "installed again" {
            builds::remove_in(&fixture.data, &build).expect("remove the build");
            files.build = Some(install_entries(&fixture.data, &build, "v1", 1, &entries));
        }
        let ready = fixture.prepare(&files).0.expect("prepare the build again");
        assert_eq!(ready.larp, prepared, "{how}");
        let texts = |folder: &Path| -> BTreeMap<String, String> {
            contents(folder)
                .into_iter()
                .filter(|(name, _)| name != PREPARED_MARK)
                .map(|(name, bytes)| (name, String::from_utf8(bytes).expect("a text")))
                .collect()
        };
        let expected = |files: &[(&str, &str)]| -> BTreeMap<String, String> {
            files
                .iter()
                .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
                .collect()
        };
        assert_eq!(
            texts(&prepared),
            expected(&[
                ("bin/SDL3.dll", sdl3),
                ("bin/run.exe", "run"),
                ("mine.txt", "mine"),
            ]),
            "{how}"
        );
        let [aside, next] = [".kept-1@v1", ".kept-2@v1"].map(|name| prepared.with_file_name(name));
        assert_eq!(ready.set_aside, BTreeSet::from([aside.clone()]), "{how}");

        // The same change again takes no more space, another program does.
        let set_aside = || fixture.prepare(&files).0.expect("the next start").set_aside;
        assert_eq!(set_aside(), BTreeSet::new(), "{how}");
        change(b"another program");
        assert_eq!(set_aside(), BTreeSet::from([aside.clone()]), "{how}");
        assert!(!next.exists(), "{how}");
        change(b"a third program");
        assert_eq!(
            set_aside(),
            BTreeSet::from([aside.clone(), next.clone()]),
            "{how}"
        );

        // An opening and a removal keep what was set aside.
        builds::recover(&fixture.data);
        builds::remove_in(&fixture.data, &build).expect("remove the build at last");
        assert_eq!(
            [texts(&aside), texts(&next)],
            [
                expected(&[
                    ("bin/SDL3.dll", "changed"),
                    ("bin/run.exe", "another program"),
                ]),
                expected(&[("bin/run.exe", "a third program")]),
            ],
            "{how}"
        );
    }
}

/// A DLSS library a person swapped in the place of the maker's lasts: through starts, a new
/// `SDL3.dll` of the list, INSTALL of the same version, and REMOVE with INSTALL. An update starts
/// with the maker's and leaves the person's in the folder before, also when the build goes at last.
#[test]
fn a_swapped_dlss_library_lasts() {
    let fixture = Fixture::new();
    let build = listed_build_with_executable("run.exe");
    let entries = |program: &str| {
        [
            ("run.exe".to_owned(), program.as_bytes().to_vec()),
            ("dlss/nvngx_dlss.dll".to_owned(), b"the maker's".to_vec()),
        ]
    };
    let one = entries("one");
    let installed = install_entries(&fixture.data, &build, "v1", 1, &one);
    let mut files = build_files(&fixture, installed);
    let prepared = fixture.prepare(&files).0.expect("prepare the build").larp;
    let library = |folder: &Path| {
        fs::read_to_string(folder.join("dlss").join("nvngx_dlss.dll")).expect("the library")
    };
    replace_file(
        &prepared.join("dlss").join("nvngx_dlss.dll"),
        b"the person's",
    );

    for step in ["a start", "another SDL3.dll", "INSTALL", "REMOVE, INSTALL"] {
        match step {
            "another SDL3.dll" => {
                let next = zip_of(&[("SDL3.dll", "the next")]);
                files.sdl3 = fixture.package(SDL3_PACKAGE, "4", next);
            }
            "INSTALL" => {
                files.build = Some(install_entries(&fixture.data, &build, "v1", 1, &one));
            }
            "REMOVE, INSTALL" => {
                builds::remove_in(&fixture.data, &build).expect("remove the build");
                files.build = Some(install_entries(&fixture.data, &build, "v1", 1, &one));
            }
            _ => {}
        }
        let ready = fixture.prepare(&files).0.expect("prepare the build again");
        assert_eq!(ready.larp, prepared, "{step}");
        assert_eq!(ready.set_aside, BTreeSet::new(), "{step}");
        assert_eq!(library(&prepared), "the person's", "{step}");
        assert_eq!(fs::read(&ready.larp_exe).expect("the program"), b"one");
    }

    let updated = install_entries(&fixture.data, &build, "v2", 2, &entries("two"));
    files.build = Some(updated);
    let ready = fixture.prepare(&files).0.expect("prepare the update");
    assert_ne!(ready.larp, prepared);
    assert_eq!(library(&ready.larp), "the maker's");
    assert_eq!(library(&prepared), "the person's");
    builds::remove_in(&fixture.data, &build).expect("remove the build at last");
    assert_eq!(library(&prepared), "the person's");
    assert!(!ready.larp.exists());
}

/// A link in the place of the program's folder stays while the installed program lies behind it.
/// Else the link itself is set aside, that folder is whole again, and the person's folder behind
/// the link keeps its own files.
#[test]
fn a_link_in_the_place_of_the_programs_folder_is_never_written_through() {
    for is_moved in [true, false] {
        let fixture = Fixture::new();
        let build = listed_build_with_executable("bin/run.exe");
        let entries = [
            ("bin/run.exe".to_owned(), b"run".to_vec()),
            ("bin/loader.dll".to_owned(), b"fsr".to_vec()),
        ];
        let installed = install_entries(&fixture.data, &build, "v1", 1, &entries);
        let files = build_files(&fixture, installed);
        let prepared = fixture.prepare(&files).0.expect("prepare the build").larp;
        let elsewhere = fixture.data.with_file_name("elsewhere");
        fs::rename(prepared.join("bin"), &elsewhere).expect("move the folder");
        if !is_moved {
            replace_file(&elsewhere.join("run.exe"), b"mine");
        }
        let before = contents(&elsewhere);
        junction::create(&elsewhere, prepared.join("bin")).expect("link the folder");

        let ready = fixture.prepare(&files).0.expect("prepare the build again");
        assert_eq!(contents(&elsewhere), before, "moved: {is_moved}");
        let aside = prepared.with_file_name(".kept-1@v1");
        let (link, set_aside) = if is_moved {
            (prepared.join("bin"), BTreeSet::new())
        } else {
            (aside.join("bin"), BTreeSet::from([aside]))
        };
        assert_eq!(ready.set_aside, set_aside, "moved: {is_moved}");
        assert!(junction::exists(link).expect("look at the link"));
        for (name, bytes) in [
            ("run.exe", b"run".as_slice()),
            ("loader.dll", b"fsr"),
            ("SDL3.dll", b"SDL3.dll"),
        ] {
            assert_eq!(
                fs::read(prepared.join("bin").join(name)).expect("the build's file"),
                bytes,
                "{name}, moved: {is_moved}"
            );
        }
    }
}

/// A prepared folder that lost its place and could not be cleared, because a file of it was held,
/// is known for SixStar's by the old version alone: neither the next install nor one that finds the
/// same files deletes that version first, and once the file is free both go.
#[test]
fn an_old_version_goes_after_the_prepared_files_it_proves() {
    for again in ["another version", "the same files"] {
        let fixture = Fixture::new();
        let data = &fixture.data;
        let build = listed_build_with_executable("run.exe");
        let entries = |text: &str| [("run.exe".to_owned(), text.as_bytes().to_vec())];
        let installed = install_entries(data, &build, "v1", 1, &entries("one"));
        let prepared = fixture
            .prepare(&build_files(&fixture, installed))
            .0
            .expect("prepare the build")
            .larp;
        let version = data.join("tools").join(short_maker(&build)).join("v1");
        let keeping = prepared.with_file_name(".keeping-v1");
        // An update whose clearing met a held file leaves both.
        let aside = data.with_file_name("aside");
        fs::create_dir_all(&aside).expect("make a folder");
        fs::rename(&prepared, aside.join("prepared")).expect("take it away");
        fs::rename(&version, aside.join("version")).expect("take the version away");
        install_entries(data, &build, "v2", 2, &entries("two"));
        fs::rename(aside.join("version"), &version).expect("put the version back");
        fs::create_dir_all(keeping.parent().expect("the prepared folders")).expect("make them");
        fs::rename(aside.join("prepared"), &keeping).expect("leave it aside");

        // The install waits about a second for the held file, hence this test's length.
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(keeping.join("run.exe"))
            .expect("hold a prepared file");
        if again == "another version" {
            install_entries(data, &build, "v3", 3, &entries("three"));
        } else {
            install_entries(data, &build, "v2", 2, &entries("two"));
        }
        assert!(version.join("files").join("run.exe").is_file(), "{again}");
        drop(held);
        builds::recover(data);
        for gone in [&version, &keeping, &prepared] {
            assert!(!gone.exists(), "{again}: {} stays", gone.display());
        }
    }
}

/// A person's own DLL in the place of a maker's, and the folders a person moved elsewhere and left
/// a link to, outlive an update and a removal; the maker's program goes.
#[test]
fn a_persons_dll_and_linked_folders_outlive_an_update_and_a_removal() {
    for updated in [true, false] {
        let fixture = Fixture::new();
        let build = listed_build_with_executable("run.exe");
        let entries = [
            ("run.exe".to_owned(), b"run".to_vec()),
            ("nvngx_dlss.dll".to_owned(), b"dlss".to_vec()),
            ("fsr/loader.dll".to_owned(), b"fsr".to_vec()),
        ];
        let installed = install_entries(&fixture.data, &build, "v1", 1, &entries);
        let prepared = fixture
            .prepare(&build_files(&fixture, installed))
            .0
            .expect("prepare the build")
            .larp;
        replace_file(&prepared.join("nvngx_dlss.dll"), b"a newer one");
        let elsewhere = fixture.data.with_file_name("elsewhere");
        fs::create_dir_all(elsewhere.join("logs")).expect("make the person's logs");
        fs::write(elsewhere.join("logs").join("play.log"), b"mine").expect("write a log");
        fs::rename(prepared.join("fsr"), elsewhere.join("fsr")).expect("move a folder");
        for name in ["fsr", "logs"] {
            junction::create(elsewhere.join(name), prepared.join(name)).expect("link the folder");
        }

        if updated {
            install_entries(&fixture.data, &build, "v2", 2, &entries);
        } else {
            builds::remove_in(&fixture.data, &build).expect("remove the build");
        }
        assert_eq!(
            contents(&elsewhere),
            BTreeMap::from([
                ("fsr/loader.dll".to_owned(), b"fsr".to_vec()),
                ("logs/play.log".to_owned(), b"mine".to_vec()),
            ]),
            "updated: {updated}"
        );
        for (name, bytes) in [
            ("nvngx_dlss.dll", b"a newer one".as_slice()),
            ("fsr/loader.dll", b"fsr"),
            ("logs/play.log", b"mine"),
        ] {
            assert_eq!(
                fs::read(prepared.join(name)).expect("the person's file"),
                bytes,
                "{name}, updated: {updated}"
            );
        }
        assert!(!prepared.join("run.exe").exists(), "updated: {updated}");
    }
}

/// The start after the list named another `SDL3.dll` replaces the one before, whose package can be
/// gone by then, and does not take it for a changed file.
#[test]
fn a_new_sdl3_dll_replaces_the_one_before() {
    let fixture = Fixture::new();
    let build = listed_build_with_executable("run.exe");
    let entries = [("run.exe".to_owned(), b"run".to_vec())];
    let installed = install_entries(&fixture.data, &build, "v1", 1, &entries);
    let mut files = build_files(&fixture, installed);
    let first = fixture.prepare(&files).0.expect("the first SDL3.dll");
    files.sdl3 = fixture.package(SDL3_PACKAGE, "4", zip_of(&[("SDL3.dll", "the next")]));
    let next = fixture.prepare(&files).0.expect("the next SDL3.dll");
    assert_eq!(next, first);
    assert_eq!(
        fs::read_to_string(next.larp.join("SDL3.dll")).expect("SDL3.dll"),
        "the next"
    );
}

/// Neither opening a data folder nor removing a build deletes anything in a folder of the person's
/// that lies behind a link where the build's folders would lie, or such a link.
#[test]
fn an_opening_and_a_removal_leave_what_a_link_leads_to() {
    let folder = TempDir::with_prefix("builds-links-").expect("a folder");
    let data = folder.path().join("data");
    let tools = data.join("tools");
    let build = listed_build_with_executable("run.exe");
    let elsewhere = folder.path().join("elsewhere");
    for name in ["mine", "empty"] {
        fs::create_dir_all(elsewhere.join(name)).expect("make the person's folder");
    }
    let own = elsewhere.join("mine").join(".notes");
    fs::write(&own, b"mine").expect("write the person's file");
    fs::create_dir_all(tools.join(".setup")).expect("make the tools");
    let maker = tools.join(short_maker(&build));
    let makers = tools.join(".setup").join("makers");
    junction::create(elsewhere.join("mine"), &maker).expect("link the versions");
    junction::create(elsewhere.join("empty"), &makers).expect("link the prepared folders");

    assert!(!builds::recover(&data));
    builds::remove_in(&data, &build).expect_err("the build's folder is a link");
    assert_eq!(fs::read(&own).expect("the person's file"), b"mine");
    for link in [&maker, &makers] {
        assert!(junction::exists(link).expect("look at the link"));
    }
}

/// Opening a data folder that Linux also uses leaves Linux's builds, the download it did not
/// finish and the folders its versions start from as they are.
#[test]
fn opening_a_data_folder_used_by_linux_too_leaves_linuxs_builds() {
    let folder = TempDir::with_prefix("builds-linux-").expect("a folder");
    let data = folder.path().join("data");
    let key = "ab".repeat(32);
    for file in [
        format!("maker-{key}/.v2.work/download"),
        format!("maker-{key}/.installed.json.new"),
        format!("maker-{key}/v1/files/run.exe"),
        format!(".setup/makers/{key}/.v1.work/run.exe"),
        format!(".setup/makers/{key}/v1/run.exe"),
    ] {
        let path = data.join("tools").join(file);
        fs::create_dir_all(path.parent().expect("a folder")).expect("make the folder");
        fs::write(path, b"linux").expect("write a file of Linux's");
    }
    let tree = |name: &str| listing(&data.join("tools").join(name));
    let (maker, setup) = (format!("maker-{key}"), ".setup");
    let before = (tree(&maker), tree(setup));
    assert!(!builds::recover(&data));
    assert_eq!((tree(&maker), tree(setup)), before);
}

fn listed_build_with_executable(executable: &str) -> crate::engine::list::Build {
    crate::engine::list::Build {
        id: "fast".to_owned(),
        name: "Fast".to_owned(),
        line: String::new(),
        repository: FAST_REPO.to_owned(),
        executable: executable.to_owned(),
        tag_prefix: None,
        tag_suffix: None,
        other_suffixes: Vec::new(),
        archive_name: None,
        archive_parts: None,
        systems: vec![System::Windows],
        makers: Vec::new(),
        not_makers: Vec::new(),
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: crate::engine::list::Engine::Larp,
    }
}

// ---- Mods in the start folder on Windows: MW-4, MW-5, MW-6, MW-9 ----

/// A judged data folder for `data`, as Play claims it, with a game folder beside it.
fn claim_in(root: &Path, data: &Path) -> crate::engine::state::DataFolder {
    let game = root.join("claim-game");
    fs::create_dir_all(&game).expect("make the game's folder");
    fs::write(game.join("game.exe"), b"MZ").expect("write the game's exe");
    let mut state = State::open(Folders {
        config: root.join("claim-config"),
        data: data.to_owned(),
    })
    .expect("open the state");
    state.settings_mut().game_folder = Some(game.clone());
    state.settings_mut().game_exe = Some(game.join("game.exe"));
    state.judge().expect("judge the data folder")
}

/// Imports an enabled local mod called `name` with `files` into `data`.
fn add_mod(
    root: &Path,
    data: &crate::engine::state::DataFolder,
    name: &str,
    files: &[(&str, &[u8])],
) {
    let source = root.join("mod-sources").join(name);
    for (path, bytes) in files {
        let path = source.join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("make the folder");
        fs::write(path, bytes).expect("write the mod's file");
    }
    crate::engine::mods::inspect(&source)
        .expect("inspect the mod")
        .import(data, &Cancel::default())
        .expect("import the mod");
}

/// Turns the mod called `name` on or off in `data`.
fn set_mod(data: &crate::engine::state::DataFolder, name: &str, on: bool) {
    let store = crate::engine::mods::Store::read(data.path()).expect("the store");
    let item = store
        .installed()
        .iter()
        .find(|item| item.name() == name)
        .expect("the mod");
    crate::engine::mods::set_enabled(data, item, on).expect("set the mod");
}

/// `path` without the `\\?\` prefix `fs::canonicalize` adds on Windows, which a junction target
/// does not carry.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path.to_owned(),
    }
}

/// A junction's target without the `\\?\` prefix a canonical path carries.
fn junction_target(link: &Path) -> PathBuf {
    plain(&junction::get_target(link).expect("the junction's target"))
}

/// Every entry below `root` with its bytes; a junction is written as its target and not entered.
fn entries_of(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, folder: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(folder).expect("list a folder") {
            let path = entry.expect("an entry").path();
            let name = path
                .strip_prefix(root)
                .expect("below the root")
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let meta = fs::symlink_metadata(&path).expect("the entry's kind");
            if meta.is_symlink() {
                let target = junction::get_target(&path).expect("the junction's target");
                out.insert(name, format!("-> {}", target.display()).into_bytes());
            } else if meta.is_dir() {
                out.insert(name, b"<dir>".to_vec());
                walk(root, &path, out);
            } else {
                out.insert(name, fs::read(&path).expect("read a file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// The store's entries, but the game record a start writes: a start that writes or rewrites it
/// with the same meaning loses nothing, while a package or `installed.json` with other bytes does.
fn store_without_record(store: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut entries = entries_of(store);
    entries.remove("game-mods.json");
    entries
}

/// The game record of what is in `game\mods-windows`, as JSON.
fn game_record(store: &Path) -> serde_json::Value {
    let text = fs::read_to_string(store.join("game-mods.json")).expect("the game record");
    serde_json::from_str(&text).expect("the game record as JSON")
}

/// `files` carrying `extra` files beyond larp's complete package.
fn files_carrying(fixture: &Fixture, version: &str, extra: &[(&str, &str)]) -> Files {
    let mut entries: Vec<(&str, &str)> = COMPLETE.iter().map(|name| (*name, *name)).collect();
    entries.extend_from_slice(extra);
    Files {
        larp: Some(fixture.package(LARP_PACKAGE, version, zip_of(&entries))),
        build: None,
        maker: Some(CardMaker::Nvidia),
        sdl3: fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"])),
        direct3d: None,
    }
}

/// The path the game opens for `file` in `files`' start folder in `data`, in UTF-16 units.
fn game_path_len(data: &Path, files: &Files, file: &str) -> usize {
    let start = start_folder(data, files).expect("the start folder");
    let executable = match &files.build {
        Some(build) => build.executable.clone(),
        None => PathBuf::from("bin").join("larp.exe"),
    };
    let path = start
        .join(executable.parent().unwrap_or_else(|| Path::new("")))
        .join("mods")
        .join(file);
    path.as_os_str().encode_wide().count()
}

/// A data folder below `base` whose path is `len` UTF-16 units long.
fn data_folder_of_len(base: &Path, len: usize) -> PathBuf {
    let mut folder = base.to_owned();
    let mut need = len - base.as_os_str().encode_wide().count();
    assert!(need >= 2, "the base path is too long");
    while need > 0 {
        let mut take = (need - 1).min(60);
        if need - (take + 1) == 1 {
            take -= 1;
        }
        assert!(take > 0, "cannot make a path of {len} units");
        folder.push("d".repeat(take));
        need -= take + 1;
    }
    fs::create_dir_all(&folder).expect("make the data folder");
    folder
}

/// MW-4: the official larp's start folder shows the enabled mod through the junction beside its
/// program, has no `mods` at the top, and `proved_larp` leaves out only SixStar's junction and an
/// empty folder.
#[test]
fn the_official_larp_shows_enabled_mods_beside_its_program_through_the_junction() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let folder = TempDir::with_prefix("mods-official-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let data = claim_in(&root, &fixture.data);
    add_mod(&root, &data, "Mod", &[("m.asi", b"code")]);
    let game_mods = fixture.data.join("game/mods-windows");
    fs::create_dir_all(&game_mods).expect("the game's mods folder");
    fs::write(game_mods.join("m.asi"), b"code").expect("what the game loads");

    // With the mod on, the junction beside the program leads to game\mods-windows.
    let ready = fixture
        .prepare(&files)
        .0
        .expect("the setup with the mod on");
    let start = ready.larp;
    let link = start.join("bin/mods");
    assert!(
        fs::symlink_metadata(&link)
            .expect("the junction")
            .is_symlink()
    );
    assert_eq!(
        junction_target(&link),
        plain(&fs::canonicalize(&game_mods).expect("the game's mods folder"))
    );
    assert_eq!(
        fs::read(link.join("m.asi")).expect("the mod's file"),
        b"code"
    );
    assert!(
        fs::symlink_metadata(start.join("mods")).is_err(),
        "the top has no mods"
    );
    assert_eq!(proved_larp(&fixture.data, &files), Some(start.clone()));

    // With the mod off, the junction is gone and the start folder is as before any mod.
    set_mod(&data, "Mod", false);
    let ready = fixture
        .prepare(&files)
        .0
        .expect("the setup with the mod off");
    assert_eq!(ready.larp, start);
    fs::symlink_metadata(start.join("bin/mods")).unwrap_err();
    assert_eq!(proved_larp(&fixture.data, &files), Some(start.clone()));

    // `proved_larp` leaves out the empty folder of a cut start, and nothing else.
    fs::create_dir_all(start.join("bin/mods")).expect("the empty folder");
    assert_eq!(proved_larp(&fixture.data, &files), Some(start.clone()));
    fs::write(start.join("bin/mods/own.asi"), b"mine").expect("the person's mod");
    assert_eq!(proved_larp(&fixture.data, &files), None);
    fs::remove_file(start.join("bin/mods/own.asi")).expect("take it away");
    fs::remove_dir(start.join("bin/mods")).expect("take the folder away");
    let elsewhere = root.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("a folder of the person's");
    junction::create(&elsewhere, start.join("bin/mods")).expect("the person's junction");
    assert_eq!(proved_larp(&fixture.data, &files), None);
}

/// MW-4: a build's start folder, with its program in `bin\` or at the top and with `mods` of its
/// own at the top and beside the program: with a mod on the junction beside the program shows
/// the mod's bytes and the release's own mods, and no `mods` folder of the release lies in the
/// start folder; all off restores the start folder whole.
#[test]
fn a_builds_start_folder_shows_enabled_mods_and_hides_the_releases_own_mods() {
    type OwnMods<'a> = &'a [(&'a str, &'a [u8])];
    let cases: [(&str, OwnMods<'_>); 4] = [
        (
            "bin/run.exe",
            &[("mods/top.asi", b"top"), ("bin/mods/side.asi", b"side")],
        ),
        ("run.exe", &[("mods/top.asi", b"top")]),
        ("bin/run.exe", &[]),
        ("run.exe", &[]),
    ];
    for (at, own_mods) in cases {
        let folder = TempDir::with_prefix("mods-build-").expect("a folder");
        let root = fs::canonicalize(folder.path()).expect("the folder exists");
        let data = root.join("data");
        fs::create_dir_all(&data).expect("make the data folder");
        let updates = updates_with(
            &root.join("config"),
            json!([build_json("fast", "Fast", FAST_REPO, at, &["windows"], &[])]),
        );
        let build = listed(&updates, "fast");
        let mut entries = probe_archive("", at);
        for (name, bytes) in own_mods {
            entries.push(((*name).to_owned(), (*bytes).to_vec()));
        }
        let installed = install_entries(&data, &build, "v1", 1, &entries);
        let fixture = Fixture::new();
        let files = build_files(&fixture, installed.clone());
        let claim = claim_in(&root, &data);
        add_mod(&root, &claim, "Mod", &[("m.asi", b"code")]);
        let game_mods = data.join("game/mods-windows");
        fs::create_dir_all(&game_mods).expect("the game's mods folder");
        fs::write(game_mods.join("m.asi"), b"code").expect("what the game loads");

        // Off first: the start folder as the release brings it, before any mod.
        set_mod(&claim, "Mod", false);
        let before = prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &files,
            &Cancel::default(),
            &mut |_| {},
        )
        .expect("the setup before any mod")
        .larp;
        let before_tree = entries_of(&before);

        // On: the junction beside the program; the release's own mods out of the start folder.
        set_mod(&claim, "Mod", true);
        let ready = prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &files,
            &Cancel::default(),
            &mut |_| {},
        )
        .expect("the setup with the mod on");
        assert_eq!(ready.larp, before);
        let parent = Path::new(at).parent().expect("the program's folder");
        let link = ready.larp.join(parent).join("mods");
        assert!(
            fs::symlink_metadata(&link)
                .expect("the junction")
                .is_symlink(),
            "{at}"
        );
        assert_eq!(
            junction_target(&link),
            plain(&fs::canonicalize(&game_mods).expect("the game's mods folder")),
            "{at}"
        );
        assert_eq!(
            fs::read(link.join("m.asi")).expect("the mod's file"),
            b"code",
            "{at}"
        );
        if parent.as_os_str().is_empty() {
            // The program lies at the top: the junction is the top's `mods`.
            assert!(
                fs::symlink_metadata(ready.larp.join("mods"))
                    .expect("the top")
                    .is_symlink()
            );
        } else {
            assert!(
                fs::symlink_metadata(ready.larp.join("mods")).is_err(),
                "{at}: the top has no mods"
            );
        }
        for (name, bytes) in own_mods {
            // The game finds the release's own mod behind the junction.
            let inside = name
                .strip_prefix("mods/")
                .or_else(|| name.split_once("/mods/").map(|(_, inside)| inside))
                .expect("a file of a mods folder");
            assert_eq!(
                fs::read(link.join(inside)).expect("the release's own mod"),
                *bytes,
                "{at}: {name}"
            );
            // The release's own file stays where the release brought it.
            assert_eq!(
                fs::read(installed.root.join(*name)).expect("the release's file"),
                *bytes,
                "{at}: {name}"
            );
        }
        assert_eq!(
            fs::read(game_mods.join("m.asi")).expect("the game's mod"),
            b"code",
            "{at}"
        );

        // Off again: the start folder exactly as it was before any mod.
        set_mod(&claim, "Mod", false);
        let after = prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &files,
            &Cancel::default(),
            &mut |_| {},
        )
        .expect("the setup with the mod off")
        .larp;
        assert_eq!(after, before, "{at}");
        assert_eq!(
            entries_of(&after),
            before_tree,
            "{at}: the start folder changed"
        );
    }
}

/// MW-6: a person's `mods` folder at the top or beside the program, an `own.asi` in the release's
/// own `mods`, and a junction leading elsewhere or nowhere: each refused with its path while a
/// mod is on, untouched, and as today with none on.
#[test]
fn a_persons_mods_stop_play_only_while_a_mod_is_on() {
    use crate::engine::mods;

    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let folder = TempDir::with_prefix("mods-person-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let data = claim_in(&root, &fixture.data);
    add_mod(&root, &data, "Mod", &[("m.asi", b"code")]);
    let start = fixture.prepare(&files).0.expect("the first setup").larp;
    set_mod(&data, "Mod", false);

    // 1. A person's `mods` folder at the top.
    let top = start.join("mods");
    fs::create_dir_all(&top).expect("the person's top mods");
    fs::write(top.join("own.asi"), b"mine").expect("the person's mod");
    set_mod(&data, "Mod", true);
    let refused = fixture.prepare(&files).0.expect_err("top mods refused");
    assert!(
        matches!(&refused, SetupError::Mods(mods::Error::OwnFolder(at)) if *at == top),
        "{refused:?}"
    );
    assert_eq!(
        fs::read(top.join("own.asi")).expect("the person's mod"),
        b"mine"
    );
    set_mod(&data, "Mod", false);
    fixture
        .prepare(&files)
        .0
        .expect("none on loads it as today");
    assert_eq!(
        fs::read(top.join("own.asi")).expect("the person's mod"),
        b"mine"
    );
    fs::remove_dir_all(&top).expect("clean up the top mods");

    // 2. A person's `mods` folder beside the program.
    let beside = start.join("bin/mods");
    fs::create_dir_all(&beside).expect("the person's beside mods");
    fs::write(beside.join("own.asi"), b"mine").expect("the person's mod");
    set_mod(&data, "Mod", true);
    let refused = fixture.prepare(&files).0.expect_err("beside mods refused");
    assert!(
        matches!(&refused, SetupError::Mods(mods::Error::OwnFolder(at)) if *at == beside),
        "{refused:?}"
    );
    assert_eq!(
        fs::read(beside.join("own.asi")).expect("the person's mod"),
        b"mine"
    );
    set_mod(&data, "Mod", false);
    fixture
        .prepare(&files)
        .0
        .expect("none on loads it as today");
    assert_eq!(
        fs::read(beside.join("own.asi")).expect("the person's mod"),
        b"mine"
    );
    fs::remove_dir_all(&beside).expect("clean up the beside mods");

    // 3. A junction that leads elsewhere.
    let elsewhere = root.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("a folder of the person's");
    fs::write(elsewhere.join("mine.asi"), b"mine").expect("a file behind it");
    junction::create(&elsewhere, &beside).expect("the person's junction");
    set_mod(&data, "Mod", true);
    let refused = fixture
        .prepare(&files)
        .0
        .expect_err("a junction elsewhere refused");
    assert!(
        matches!(&refused, SetupError::Mods(mods::Error::OwnFolder(at)) if *at == beside),
        "{refused:?}"
    );
    assert_eq!(junction_target(&beside), plain(&elsewhere));
    assert_eq!(
        fs::read(elsewhere.join("mine.asi")).expect("behind it"),
        b"mine"
    );
    set_mod(&data, "Mod", false);
    fixture
        .prepare(&files)
        .0
        .expect("none on leaves it as today");
    assert_eq!(junction_target(&beside), plain(&elsewhere));
    fs::remove_dir(&beside).expect("remove the junction");

    // 4. A junction that leads nowhere.
    let nowhere = root.join("nowhere");
    junction::create(&nowhere, &beside).expect("the broken junction");
    set_mod(&data, "Mod", true);
    let refused = fixture
        .prepare(&files)
        .0
        .expect_err("a junction nowhere refused");
    assert!(
        matches!(&refused, SetupError::Mods(mods::Error::OwnFolder(at)) if *at == beside),
        "{refused:?}"
    );
    assert!(
        fs::symlink_metadata(&beside)
            .expect("the junction")
            .is_symlink()
    );
    assert_eq!(junction_target(&beside), plain(&nowhere));
    set_mod(&data, "Mod", false);
    fixture
        .prepare(&files)
        .0
        .expect("none on leaves it as today");
    assert!(
        fs::symlink_metadata(&beside)
            .expect("the junction stays")
            .is_symlink()
    );
    fs::remove_dir(&beside).expect("remove the junction");
    drop(data);

    // 5. An `own.asi` in the release's own `mods`, in the version's folder and in the start
    // folder, on an official larp whose release carries a mod of its own.
    let fixture = Fixture::new();
    let files = files_carrying(&fixture, "v1", &[("Larp/bin/mods/release.asi", "release")]);
    let folder = TempDir::with_prefix("mods-release-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let data = claim_in(&root, &fixture.data);
    add_mod(&root, &data, "Mod", &[("m.asi", b"code")]);
    set_mod(&data, "Mod", false);
    let start = fixture.prepare(&files).0.expect("no mod is on yet").larp;
    assert_eq!(
        fs::read(start.join("bin/mods/release.asi")).expect("the release's own mod"),
        b"release"
    );
    let release_mods = fixture
        .data
        .join("tools")
        .join(LARP_PACKAGE)
        .join("v1")
        .join("files/Larp/bin/mods");
    let added = release_mods.join("own.asi");
    fs::write(&added, b"mine").expect("the person's file in the version's mods");
    set_mod(&data, "Mod", true);
    let refused = fixture
        .prepare(&files)
        .0
        .expect_err("release mods added file refused");
    assert!(
        matches!(&refused, SetupError::Mods(mods::Error::Stray(at)) if *at == added),
        "{refused:?}"
    );
    assert_eq!(fs::read(&added).expect("still there"), b"mine");
    set_mod(&data, "Mod", false);
    fixture
        .prepare(&files)
        .0
        .expect("none on loads it as today");
    fs::remove_file(&added).expect("clean up");

    let in_start = start.join("bin/mods/own.asi");
    fs::write(&in_start, b"mine").expect("the person's file in the start folder's mods");
    set_mod(&data, "Mod", true);
    let refused = fixture
        .prepare(&files)
        .0
        .expect_err("start mods added file refused");
    assert!(
        matches!(&refused, SetupError::Mods(mods::Error::Stray(at)) if *at == in_start),
        "{refused:?}"
    );
    assert_eq!(fs::read(&in_start).expect("still there"), b"mine");
    assert_eq!(
        fs::read(start.join("bin/mods/release.asi")).expect("the release's own mod stays"),
        b"release"
    );
    set_mod(&data, "Mod", false);
    fixture
        .prepare(&files)
        .0
        .expect("none on loads it as today");
    assert_eq!(fs::read(&in_start).expect("still there"), b"mine");
    fs::remove_file(&in_start).expect("clean up");
}

/// MW-5: removing a build and installing a newer version of it with a mod on leave
/// `game\mods-windows`, the store and a settings file the game wrote as they were, and take the
/// start folder and its junction by themselves.
#[test]
fn a_builds_removal_and_update_with_a_mod_on_keep_the_games_mods() {
    let folder = TempDir::with_prefix("mods-build-clear-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let data = root.join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &root.join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "bin/run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let v1 = install_entries(&data, &build, "v1", 1, &probe_archive("", "bin/run.exe"));
    let fixture = Fixture::new();
    let mut files = build_files(&fixture, v1);
    let claim = claim_in(&root, &data);
    add_mod(&root, &claim, "Mod", &[("m.asi", b"code")]);
    let game_mods = data.join("game/mods-windows");
    fs::create_dir_all(game_mods.join("m")).expect("the game's mods folder");
    fs::write(game_mods.join("m.asi"), b"code").expect("the mod's code");
    fs::write(game_mods.join("m/settings.ini"), b"set").expect("a settings file the game wrote");
    let store = data.join("tools/.mods-windows");
    let kept_mods = entries_of(&game_mods);
    let kept_store = store_without_record(&store);

    let v1_start = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the start with the mod on")
    .larp;
    let kept_record = game_record(&store);
    assert_eq!(
        junction_target(&v1_start.join("bin/mods")),
        plain(&fs::canonicalize(&game_mods).expect("the game's mods folder"))
    );
    // A file a mod or the game wrote is reached at the path the game opens it by.
    assert_eq!(
        fs::read(v1_start.join("bin/mods/m/settings.ini")).expect("the settings file"),
        b"set"
    );

    // Installing a newer version removes the old start folder and its junction by themselves.
    let v2_archive = zip_bytes(&probe_archive("", "bin/run.exe"));
    let server = Server::of(&v2_archive);
    let v2 = release_of(&build, "v2", 2, &server, &v2_archive);
    let updated = builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &v2,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the update");
    assert!(
        !v1_start.exists(),
        "the old start folder goes with its junction"
    );
    assert_eq!(
        entries_of(&game_mods),
        kept_mods,
        "game\\mods-windows changed"
    );
    assert_eq!(
        store_without_record(&store),
        kept_store,
        "the store changed"
    );
    assert_eq!(game_record(&store), kept_record, "the game record changed");

    files.build = Some(updated);
    let v2_start = prepare_with(
        &Conduct::through(fixture.server.door),
        &data,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the start of the newer build")
    .larp;
    assert_eq!(
        junction_target(&v2_start.join("bin/mods")),
        plain(&fs::canonicalize(&game_mods).expect("the game's mods folder"))
    );
    assert_eq!(
        fs::read(v2_start.join("bin/mods/m/settings.ini")).expect("the settings file"),
        b"set"
    );
    assert_eq!(
        entries_of(&game_mods),
        kept_mods,
        "game\\mods-windows changed"
    );
    assert_eq!(
        store_without_record(&store),
        kept_store,
        "the store changed"
    );
    assert_eq!(game_record(&store), kept_record, "the game record changed");

    // Removing the build takes its start folder and junction, and nothing else.
    builds::remove_in(&data, &build).expect("remove the build");
    assert!(
        !v2_start.exists(),
        "the start folder goes with its junction"
    );
    assert_eq!(
        entries_of(&game_mods),
        kept_mods,
        "game\\mods-windows changed"
    );
    assert_eq!(
        store_without_record(&store),
        kept_store,
        "the store changed"
    );
    assert_eq!(game_record(&store), kept_record, "the game record changed");
    assert_eq!(
        fs::read(game_mods.join("m/settings.ini")).expect("the settings file"),
        b"set"
    );
    drop(claim);
}

/// MW-5: a start ended between the junction's two steps leaves an empty `mods` folder; the next
/// start removes it and is whole.
#[test]
fn an_empty_mods_folder_at_the_junctions_place_is_made_a_junction_again() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let folder = TempDir::with_prefix("mods-cut-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let data = claim_in(&root, &fixture.data);
    add_mod(&root, &data, "Mod", &[("m.asi", b"code")]);
    let game_mods = fixture.data.join("game/mods-windows");
    fs::create_dir_all(&game_mods).expect("the game's mods folder");
    fs::write(game_mods.join("m.asi"), b"code").expect("what the game loads");

    let start = fixture
        .prepare(&files)
        .0
        .expect("the start with the mod on")
        .larp;
    let link = start.join("bin/mods");
    junction::delete(&link).expect("take the junction away");
    fs::create_dir_all(&link).expect("what a cut between the junction's two steps leaves");
    assert!(
        fs::symlink_metadata(&link)
            .expect("the empty folder")
            .is_dir()
    );

    let again = fixture.prepare(&files).0.expect("the next start");
    assert_eq!(again.larp, start);
    assert!(
        fs::symlink_metadata(&link)
            .expect("the junction")
            .is_symlink()
    );
    assert_eq!(
        fs::read(link.join("m.asi")).expect("the mod's file"),
        b"code"
    );
}

/// MW-5: a data folder renamed by hand and chosen again has the junction pointed at the new
/// place, and nothing is read from or written to the old one.
#[test]
fn a_renamed_data_folder_points_the_junction_at_the_new_place() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let root = fixture
        .data
        .parent()
        .expect("the fixture's folder")
        .to_owned();
    let old = fixture.data.clone();
    let data = claim_in(&root, &old);
    add_mod(&root, &data, "Mod", &[("m.asi", b"code")]);
    let game_mods = old.join("game/mods-windows");
    fs::create_dir_all(&game_mods).expect("the game's mods folder");
    fs::write(game_mods.join("m.asi"), b"code").expect("what the game loads");
    let start = fixture
        .prepare(&files)
        .0
        .expect("the start before the move")
        .larp;
    assert_eq!(
        junction_target(&start.join("bin/mods")),
        plain(&fs::canonicalize(old.join("game/mods-windows")).expect("the game's mods folder"))
    );
    drop(data);

    let moved = root.join("moved-data");
    fs::rename(&old, &moved).expect("rename the data folder by hand");
    assert!(!old.exists());
    let ready = prepare_with(
        &Conduct::through(fixture.server.door),
        &moved,
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the start in the renamed data folder");
    let link = ready.larp.join("bin/mods");
    assert_eq!(
        junction_target(&link),
        plain(
            &fs::canonicalize(moved.join("game/mods-windows")).expect("the new game's mods folder")
        )
    );
    assert_eq!(
        fs::read(link.join("m.asi")).expect("the mod's file"),
        b"code"
    );
    assert!(!old.exists(), "nothing was written to the old place");
    assert!(moved.join("tools/.mods-windows/installed.json").is_file());
}

/// A listed mod called `name` with the one file `file`, needing a helper `hook` with the one file
/// `helper_file`, both served as the bytes `code`.
fn listed_with_helper(
    folder: &Path,
    name: &str,
    file: &str,
    helper_file: &str,
) -> (crate::engine::list::Mod, Vec<crate::engine::list::Helper>) {
    let bytes = b"code";
    let sum = digest::digest(&digest::SHA256, bytes);
    let hash: String = sum
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["mods"] = json!([{
        "id": "tall", "name": name, "line": "Warm light", "credits": "Light kit", "licence": "MIT",
        "needs": ["hook"],
        "files": [{"kind": "plain", "size": bytes.len(), "sha256": &hash,
            "addresses": ["https://mods.example/tall"], "installed": [file]}]
    }]);
    list["helpers"] = json!([{
        "id": "hook", "name": "Shared hook", "licence": "MIT", "credits": "Hook kit",
        "files": [{"kind": "plain", "size": bytes.len(), "sha256": &hash,
            "addresses": ["https://mods.example/hook"], "installed": [helper_file]}]
    }]);
    let lists = Lists::open_from(folder, LIST_KEY, &list.to_string()).expect("the test list");
    let current = lists.current();
    (current.mods[0].clone(), current.helpers.clone())
}

/// MW-9: a data folder so long that a mod's file comes to 260 units at the game's path and less in
/// `game\mods-windows` is refused before any download; installed at 259, a build chosen whose
/// start folder is longer refuses Play with that sentence.
#[test]
fn a_mod_path_over_259_units_is_refused_at_install_and_play() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let base = TempDir::with_prefix("mods-long-").expect("a folder");
    let base = plain(&fs::canonicalize(base.path()).expect("the folder exists"));
    let file = "m.asi";
    let probe = data_folder_of_len(&base, 120);
    let probe_len = game_path_len(&probe, &files, file);
    let long = data_folder_of_len(&base, 120 + (260 - probe_len));
    assert_eq!(game_path_len(&long, &files, file), 260);
    let windows_path = long
        .join("game/mods-windows")
        .join(file)
        .as_os_str()
        .encode_wide()
        .count();
    assert!(windows_path < 260, "{windows_path}");
    let refused =
        check_mod_paths(&long, &files, "Tall", [file]).expect_err("a path of 260 units is refused");
    assert_eq!(refused.name, "Tall");
    assert_eq!(refused.path.as_os_str().encode_wide().count(), 260);
    let sentence = refused.to_string();
    assert_eq!(
        sentence,
        "The path of your data folder is too long for the mod \"Tall\". Move the data folder to a \
         shorter path."
    );
    assert!(
        !long.join("tools").exists(),
        "nothing was downloaded or copied"
    );

    let shorter = data_folder_of_len(&base, 120 + (259 - probe_len));
    assert_eq!(game_path_len(&shorter, &files, file), 259);
    check_mod_paths(&shorter, &files, "Tall", [file]).expect("259 units are allowed");

    // Installed at 259 under a build whose program is at its top, then a build chosen whose start
    // folder is longer: Play is refused with that sentence.
    let at_259 = data_folder_of_len(&base, 208);
    let updates = updates_with(
        &base.join("updates"),
        json!([
            build_json("fast", "Fast", FAST_REPO, "run.exe", &["windows"], &[]),
            build_json(
                "slow",
                "Slow",
                "https://forge.example/maker/slow",
                "run.exe",
                &["windows"],
                &[],
            ),
        ]),
    );
    let fast = listed(&updates, "fast");
    let slow = listed(&updates, "slow");
    let short_entries = [("run.exe".to_owned(), b"run".to_vec())];
    let fast_installed = install_entries(&at_259, &fast, "v1", 1, &short_entries);
    let slow_installed = install_entries(&at_259, &slow, "v1.0", 1, &short_entries);
    let short_files = build_files(&fixture, fast_installed);
    let long_files = build_files(&fixture, slow_installed);
    assert_eq!(game_path_len(&at_259, &short_files, file), 259);
    let long_len = game_path_len(&at_259, &long_files, file);
    assert!(long_len > 259, "{long_len}");
    let short_start = start_folder(&at_259, &short_files).expect("the short start folder");
    let long_start = start_folder(&at_259, &long_files).expect("the long start folder");
    assert!(
        long_start.as_os_str().encode_wide().count()
            > short_start.as_os_str().encode_wide().count()
    );
    check_mod_paths(&at_259, &short_files, "Tall", [file]).expect("installed at 259");
    let refused = check_mod_paths(&at_259, &long_files, "Tall", [file])
        .expect_err("the longer build is refused");
    assert_eq!(refused.name, "Tall");

    let claim = claim_in(&base, &at_259);
    add_mod(&base, &claim, "Tall", &[(file, b"code")]);
    let refused = prepare(&claim, &long_files, &Cancel::default(), &mut |_| {})
        .expect_err("Play is refused for the longer build");
    assert!(
        matches!(&refused, SetupError::TooLong(error) if error.name == "Tall"),
        "{refused:?}"
    );
    let sentence = refused.to_string();
    assert_eq!(
        sentence,
        "The path of your data folder is too long for the mod \"Tall\". Move the data folder to a \
         shorter path."
    );
    assert!(
        !at_259.join("tools/.setup/makers").exists(),
        "Play wrote before the refusal"
    );

    // A helper's file is counted at Play too: the mod's own file fits, the helper's does not.
    let helper_file = "a-long-helper-file-name.dll";
    let (entry, helpers) = listed_with_helper(&base.join("list"), "Tall", file, helper_file);
    let server = Server::of(b"code");
    let with_helper = claim_in(&base, &shorter);
    mods::install_with(
        &Conduct::through(server.door),
        &with_helper,
        &entry,
        &helpers,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install the mod with its helper");
    assert_eq!(game_path_len(&shorter, &files, file), 259);
    let refused = prepare(&with_helper, &files, &Cancel::default(), &mut |_| {})
        .expect_err("the helper's file is too long at Play");
    assert!(
        matches!(&refused, SetupError::TooLong(error) if error.name == "Tall"),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        "The path of your data folder is too long for the mod \"Tall\". Move the data folder to a \
         shorter path."
    );
    assert!(
        !shorter.join("tools/.setup").exists(),
        "Play wrote before the refusal"
    );
}

/// A data folder copied by a tool that copies what a junction leads to leaves the mods' files as a
/// real folder where the junction was: the next start takes it away and puts its own junction or
/// nothing there; a person's own folder with other files stays, refused while a mod is on.
#[test]
fn a_copied_mods_folder_in_the_junctions_place_goes_and_a_persons_stays() {
    let fixture = Fixture::new();
    let files = fixture.files("v1", &COMPLETE);
    let folder = TempDir::with_prefix("mods-copy-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let data = claim_in(&root, &fixture.data);
    add_mod(
        &root,
        &data,
        "Mod",
        &[("m.asi", b"code"), ("m.ini", b"set")],
    );
    let game_mods = fixture.data.join("game/mods-windows");
    let copy = |into: &Path| {
        // What robocopy /E, xcopy /E or Copy-Item -Recurse leave: the junction's target copied.
        fs::create_dir_all(into).expect("make the copy");
        for entry in fs::read_dir(&game_mods).expect("the game's mods") {
            let entry = entry.expect("an entry");
            if fs::symlink_metadata(entry.path())
                .expect("its kind")
                .is_file()
            {
                fs::copy(entry.path(), into.join(entry.file_name())).expect("copy a file");
            }
        }
    };
    let start = fixture
        .prepare(&files)
        .0
        .expect("the start with the mod on")
        .larp;
    let link = start.join("bin/mods");
    for any_on in [true, false] {
        junction::delete(&link).expect("take SixStar's junction away");
        fs::remove_dir(&link).expect("its empty folder too");
        copy(&link);
        set_mod(&data, "Mod", any_on);
        let ready = fixture.prepare(&files).0;
        assert!(
            ready.is_ok(),
            "{any_on}: {:?}",
            ready.map(|ready| ready.larp)
        );
        if any_on {
            assert!(
                fs::symlink_metadata(&link)
                    .expect("the junction")
                    .is_symlink()
            );
            assert_eq!(fs::read(link.join("m.asi")).expect("the mod"), b"code");
        } else {
            assert!(fs::symlink_metadata(&link).is_err(), "{any_on}");
        }
    }
    set_mod(&data, "Mod", true);
    fixture.prepare(&files).0.expect("the mod on again");
    junction::delete(&link).expect("take SixStar's junction away");
    fs::remove_dir(&link).expect("its empty folder too");
    copy(&link);
    fs::write(link.join("own.asi"), b"own").expect("the person's mod");
    let before = entries_of(&link);
    let refused = fixture.prepare(&files).0;
    assert!(
        matches!(&refused, Err(SetupError::Mods(crate::engine::mods::Error::OwnFolder(at))) if *at == link),
        "{:?}",
        refused.map(|ready| ready.larp)
    );
    assert_eq!(entries_of(&link), before);
}

/// An archive's empty `mods` folder is the release's own: a mod on starts, and with none on the
/// release's empty folder is in the start folder.
#[test]
fn an_empty_mods_folder_of_the_release_stops_no_start() {
    let folder = TempDir::with_prefix("mods-empty-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let data = root.join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &root.join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "bin/run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let mut entries = probe_archive("", "bin/run.exe");
    entries.push(("bin/mods/".to_owned(), Vec::new()));
    let installed = install_entries(&data, &build, "v1", 1, &entries);
    let fixture = Fixture::new();
    let files = build_files(&fixture, installed);
    let claim = claim_in(&root, &data);
    add_mod(&root, &claim, "Mod", &[("m.asi", b"code")]);
    set_mod(&claim, "Mod", false);
    let prepare = || {
        prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &files,
            &Cancel::default(),
            &mut |_| {},
        )
    };
    let start = prepare().expect("the start with none on").larp;
    assert!(
        start.join("bin/mods").is_dir(),
        "the release's empty mods folder"
    );
    set_mod(&claim, "Mod", true);
    let ready = prepare();
    assert!(ready.is_ok(), "{:?}", ready.map(|ready| ready.larp));
    assert!(
        fs::symlink_metadata(start.join("bin/mods"))
            .expect("the junction")
            .is_symlink()
    );
    set_mod(&claim, "Mod", false);
    prepare().expect("none on again");
    let back = fs::symlink_metadata(start.join("bin/mods")).expect("the release's folder");
    assert!(!back.is_symlink() && back.is_dir());
}

/// R5-a: what a build's own mod wrote beside itself while no mod was on moves into
/// `game\mods-windows` when a mod is turned on; a code file there still refuses with its path; a
/// file whose place there is taken goes to `game\mods-windows-set-aside`, and nothing is
/// overwritten; a start cut between two moves loses nothing.
#[test]
fn a_builds_own_setting_moves_where_the_mods_load() {
    let folder = TempDir::with_prefix("mods-take-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let data = root.join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &root.join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "bin/run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let mut entries = probe_archive("", "bin/run.exe");
    entries.push(("bin/mods/side.asi".to_owned(), b"side".to_vec()));
    entries.push(("bin/mods/side/a.txt".to_owned(), b"a".to_vec()));
    let installed = install_entries(&data, &build, "v1", 1, &entries);
    let fixture = Fixture::new();
    let files = build_files(&fixture, installed);
    let claim = claim_in(&root, &data);
    add_mod(&root, &claim, "Mod", &[("m.asi", b"code")]);
    set_mod(&claim, "Mod", false);
    let prepare = || {
        prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &files,
            &Cancel::default(),
            &mut |_| {},
        )
    };
    let start = prepare().expect("the first start").larp;
    let mods = start.join("bin/mods");
    let game_mods = data.join("game/mods-windows");
    fs::write(mods.join("side/settings.ini"), b"set").expect("its setting");
    fs::write(mods.join("side/log.txt"), b"log").expect("its log");
    // A start cut between two moves: one file already moved where the next one goes.
    fs::create_dir_all(game_mods.join("side")).expect("the game's mods folder");
    fs::rename(mods.join("side/log.txt"), game_mods.join("side/log.txt")).expect("the cut");
    set_mod(&claim, "Mod", true);
    prepare().expect("the start with the mod on");
    assert!(
        fs::symlink_metadata(&mods)
            .expect("the junction")
            .is_symlink()
    );
    assert_eq!(
        fs::read(game_mods.join("side/settings.ini")).expect("its setting"),
        b"set"
    );
    assert_eq!(
        fs::read(game_mods.join("side/log.txt")).expect("its log"),
        b"log"
    );

    // A code file the build's mod wrote still refuses by its path.
    set_mod(&claim, "Mod", false);
    prepare().expect("none on");
    assert_eq!(
        fs::read(game_mods.join("side/settings.ini")).expect("the waiting setting"),
        b"set"
    );
    let own = mods.join("own.asi");
    fs::write(&own, b"own").expect("a code file");
    set_mod(&claim, "Mod", true);
    let refused = prepare();
    assert!(
        matches!(&refused, Err(SetupError::Mods(crate::engine::mods::Error::Stray(at))) if *at == own),
        "{:?}",
        refused.map(|ready| ready.larp)
    );
    fs::remove_file(&own).expect("take the code file away");

    // A file whose place in `game\mods-windows` is taken goes to the set-aside folder and
    // overwrites nothing: the start goes on with the setting that was there, and the waiting file
    // lies beside it.
    set_mod(&claim, "Mod", false);
    prepare().expect("none on again");
    let waiting = mods.join("side/settings.ini");
    fs::write(&waiting, b"new").expect("its new setting");
    set_mod(&claim, "Mod", true);
    let ready = prepare();
    assert!(ready.is_ok(), "{:?}", ready.map(|ready| ready.larp));
    assert!(
        fs::symlink_metadata(&mods)
            .expect("the junction")
            .is_symlink()
    );
    assert_eq!(
        fs::read(game_mods.join("side/settings.ini")).expect("the setting"),
        b"set"
    );
    assert_eq!(
        fs::read(data.join("game/mods-windows-set-aside/settings.ini")).expect("the waiting file"),
        b"new"
    );
}

/// Every file below `root` with its text; empty when `root` is not there.
fn texts_of(root: &Path) -> BTreeMap<String, String> {
    if !root.is_dir() {
        return BTreeMap::new();
    }
    entries_of(root)
        .into_iter()
        .filter(|(_, bytes)| bytes != b"<dir>")
        .map(|(name, bytes)| (name, String::from_utf8_lossy(&bytes).into_owned()))
        .collect()
}

/// Copies the folder `from` whole into `to`, leaving a real folder where a junction stood, as
/// robocopy, xcopy and Copy-Item do.
fn robocopy(from: &Path, to: &Path) {
    let status = Command::new("robocopy")
        .arg(plain(from))
        .arg(plain(to))
        .args(["/E", "/R:1", "/W:1", "/NFL", "/NDL", "/NP"])
        .status()
        .expect("run robocopy");
    assert!(status.code().is_some_and(|code| code < 8), "{status:?}");
}

/// W1: a build brings a mod of its own that writes `settings.ini` and a note in a folder of its
/// own each time it plays. With a mod of the page turned off and on again over three rounds,
/// every start goes on; with a mod on it finds the settings it last had with one on, and what the
/// build's mod wrote with none on lies in the set-aside folder, none of it overwritten.
/// Eight starts take a few seconds, hence this test's length.
#[test]
fn a_builds_mod_keeps_the_settings_it_last_saved_with_mods_on() {
    let folder = TempDir::with_prefix("mods-rounds-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let data = root.join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &root.join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "bin/run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    let mut entries = probe_archive("", "bin/run.exe");
    entries.push(("bin/mods/side.asi".to_owned(), b"side".to_vec()));
    let installed = install_entries(&data, &build, "v1", 1, &entries);
    let fixture = Fixture::new();
    let files = build_files(&fixture, installed);
    let claim = claim_in(&root, &data);
    add_mod(&root, &claim, "Mod", &[("m.asi", b"code")]);
    set_mod(&claim, "Mod", false);
    let prepare = || {
        prepare_with(
            &Conduct::through(fixture.server.door),
            &data,
            &files,
            &Cancel::default(),
            &mut |_| {},
        )
    };
    let start = prepare().expect("the first start with none on").larp;
    let mods = start.join("bin/mods");
    let game = data.join("game/mods-windows");
    let aside = data.join("game/mods-windows-set-aside");
    // The build's mod at work, wherever the game loaded it from.
    let play = |session: &str| {
        fs::write(mods.join("settings.ini"), session).expect("its settings");
        fs::create_dir_all(mods.join("memo")).expect("its own folder");
        fs::write(mods.join("memo/note.txt"), format!("note {session}")).expect("its note");
    };
    play("off 1");
    set_mod(&claim, "Mod", true);
    prepare().expect("the first start with the mod on");
    assert_eq!(texts_of(&game)["settings.ini"], "off 1");
    assert_eq!(texts_of(&game)["memo/note.txt"], "note off 1");
    play("on 1");
    for round in 2_usize..=4 {
        set_mod(&claim, "Mod", false);
        prepare().expect("a start with none on");
        play(&format!("off {round}"));
        set_mod(&claim, "Mod", true);
        let ready = prepare();
        assert!(
            ready.is_ok(),
            "round {round}: {:?}",
            ready.map(|ready| ready.larp)
        );
        assert!(
            fs::symlink_metadata(&mods)
                .expect("the junction")
                .is_symlink(),
            "round {round}"
        );
        let found = texts_of(&game);
        assert_eq!(found["settings.ini"], format!("on {}", round - 1));
        assert_eq!(found["memo/note.txt"], format!("note on {}", round - 1));
        let waiting = texts_of(&aside);
        assert_eq!(waiting.len(), 2 * (round - 1), "round {round}: {waiting:?}");
        for earlier in 2..=round {
            let settings = format!("off {earlier}");
            let note = format!("note off {earlier}");
            assert!(
                waiting.values().any(|text| *text == settings),
                "round {round}: {settings} was overwritten or lost: {waiting:?}"
            );
            assert!(
                waiting.values().any(|text| *text == note),
                "round {round}: {note} was overwritten or lost: {waiting:?}"
            );
        }
        play(&format!("on {round}"));
    }
    assert_eq!(texts_of(&game)["settings.ini"], "on 4");
    assert_eq!(texts_of(&game)["memo/note.txt"], "note on 4");
}

/// W2: a start refused for a code file beside a build's own mod, and one refused because a mod of
/// the page and the build's own mod bring one file: neither moves anything, and with the mod of
/// the page off again the build's mod still finds its settings beside itself.
#[test]
fn a_refused_start_keeps_a_builds_mod_its_settings() {
    for case in ["code", "clash"] {
        let folder = TempDir::with_prefix("mods-refused-").expect("a folder");
        let root = fs::canonicalize(folder.path()).expect("the folder exists");
        let data = root.join("data");
        fs::create_dir_all(&data).expect("make the data folder");
        let updates = updates_with(
            &root.join("config"),
            json!([build_json(
                "fast",
                "Fast",
                FAST_REPO,
                "bin/run.exe",
                &["windows"],
                &[]
            )]),
        );
        let build = listed(&updates, "fast");
        let mut entries = probe_archive("", "bin/run.exe");
        entries.push(("bin/mods/side.asi".to_owned(), b"side".to_vec()));
        let installed = install_entries(&data, &build, "v1", 1, &entries);
        let fixture = Fixture::new();
        let files = build_files(&fixture, installed);
        let claim = claim_in(&root, &data);
        let page: &[(&str, &[u8])] = if case == "clash" {
            &[("side.asi", b"another side")]
        } else {
            &[("m.asi", b"code")]
        };
        add_mod(&root, &claim, "Mod", page);
        set_mod(&claim, "Mod", false);
        let prepare = || {
            prepare_with(
                &Conduct::through(fixture.server.door),
                &data,
                &files,
                &Cancel::default(),
                &mut |_| {},
            )
        };
        let start = prepare().expect("the first start with none on").larp;
        let mods = start.join("bin/mods");
        let game = data.join("game/mods-windows");
        let (setting, code) = if case == "clash" {
            (mods.join("settings.ini"), mods.join("side.asi"))
        } else {
            (mods.join("own.ini"), mods.join("own.asi"))
        };
        if case == "clash" {
            fs::write(&setting, b"set").expect("the build's mod settings");
        } else {
            fs::write(&code, b"own").expect("the person's mod");
            fs::write(&setting, b"own set").expect("its settings");
        }
        let bytes = fs::read(&setting).expect("the settings");
        set_mod(&claim, "Mod", true);
        let refused = prepare();
        let refused_right = match case {
            "clash" => matches!(
                &refused,
                Err(SetupError::Mods(crate::engine::mods::Error::BuildConflict(
                    _
                )))
            ),
            _ => matches!(
                &refused,
                Err(SetupError::Mods(crate::engine::mods::Error::Stray(at))) if *at == code
            ),
        };
        assert!(
            refused_right,
            "{case}: {:?}",
            refused.map(|ready| ready.larp)
        );
        assert_eq!(
            fs::read(&setting).expect("the settings"),
            bytes,
            "{case}: the refusal moved the settings"
        );
        assert!(
            fs::symlink_metadata(&game).is_err(),
            "{case}: the refusal moved a file into game\\mods-windows"
        );
        set_mod(&claim, "Mod", false);
        prepare().expect("off again");
        assert_eq!(
            fs::read(&setting).expect("the settings beside its mod"),
            bytes,
            "{case}: the build's mod lost its settings"
        );
        if case == "code" {
            assert_eq!(
                fs::read(&code).expect("the mod beside its settings"),
                b"own"
            );
        }
    }
}

/// W3: a data folder copied by robocopy leaves a real folder where the junction stood, holding
/// what `game\mods-windows` does. A file of that copy held by another program while the copy
/// should go: the start is refused with its path, or goes on; no part of the copy is loaded, now
/// or at the next start, with a mod on and with none on.
/// The first start waits about a second for the held file (while_in_use's patience), hence this
/// test's length.
#[test]
fn a_held_copy_of_the_mods_folder_is_never_loaded_in_part() {
    for any_on in [false, true] {
        let fixture = Fixture::new();
        let files = fixture.files("v1", &COMPLETE);
        let folder = TempDir::with_prefix("mods-held-copy-").expect("a folder");
        let root = fs::canonicalize(folder.path()).expect("the folder exists");
        let claim = claim_in(&root, &fixture.data);
        add_mod(
            &root,
            &claim,
            "Mod",
            &[("a.asi", b"first"), ("b.asi", b"second"), ("c.ini", b"set")],
        );
        let prepare = |data: &Path| {
            prepare_with(
                &Conduct::through(fixture.server.door),
                data,
                &files,
                &Cancel::default(),
                &mut |_| {},
            )
        };
        prepare(&fixture.data).expect("the start before the copy");
        let config = fixture.data.join("game/mods-windows/c.ini");
        let mut rights = fs::metadata(&config).expect("its rights").permissions();
        rights.set_readonly(true);
        fs::set_permissions(&config, rights).expect("mark it read-only");
        let moved = root.join("moved");
        robocopy(&fixture.data, &moved);
        let claim = claim_in(&root.join("again"), &moved);
        set_mod(&claim, "Mod", any_on);
        let link = prepared_larp(&moved, &files)
            .expect("the start folder")
            .join("bin/mods");
        assert!(
            matches_shape(&link, Shape::Dir),
            "{any_on}: a real folder where the junction stood"
        );
        let copy = entries_of(&link);
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(link.join("b.asi"))
            .expect("hold a file of the copy");
        let first = prepare(&moved);
        match &first {
            Ok(_) => {
                assert!(
                    !moved.join("tools/.setup/.copied-mods").exists(),
                    "{any_on}"
                );
                if any_on {
                    assert!(
                        fs::symlink_metadata(&link)
                            .expect("the junction")
                            .is_symlink(),
                        "{any_on}"
                    );
                } else {
                    assert!(
                        fs::symlink_metadata(&link).is_err(),
                        "{any_on}: the copy was left in the start folder"
                    );
                }
            }
            Err(refused) => {
                assert!(
                    matches!(
                        refused,
                        SetupError::InUse { path } if *path == link || path.ends_with("b.asi")
                    ),
                    "{any_on}: the refusal names the copy or its held file: {refused:?}"
                );
                assert_eq!(
                    entries_of(&link),
                    copy,
                    "{any_on}: the refused start changed the copy"
                );
            }
        }
        drop(held);
        let second = prepare(&moved);
        assert!(
            second.is_ok(),
            "{any_on}: {:?}",
            second.map(|ready| ready.larp)
        );
        assert!(
            !moved.join("tools/.setup/.copied-mods").exists(),
            "{any_on}"
        );
        if any_on {
            assert!(
                fs::symlink_metadata(&link)
                    .expect("the junction")
                    .is_symlink(),
                "{any_on}"
            );
            assert_eq!(
                junction_target(&link),
                plain(
                    &fs::canonicalize(moved.join("game/mods-windows"))
                        .expect("the game's mods folder")
                ),
                "{any_on}"
            );
            assert_eq!(
                fs::read(link.join("b.asi")).expect("the mod's file"),
                b"second",
                "{any_on}"
            );
        } else {
            assert!(
                fs::symlink_metadata(&link).is_err(),
                "{any_on}: no part of the copy stays in the start folder"
            );
        }
    }
}

/// A build whose record another program holds names the record's path in the sentence `--play`
/// prints, as the window says it.
/// Takes the wait: the record is held for longer than the reads wait.
#[test]
fn a_held_build_record_is_named_by_its_path() {
    let folder = TempDir::with_prefix("builds-in-use-").expect("a folder");
    let data = folder.path().join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates_with(
        &folder.path().join("config"),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&updates, "fast");
    install_entries(&data, &build, "v1", 1, &probe_archive("", "run.exe"));
    let record = data
        .join("tools")
        .join(short_maker(&build))
        .join(".installed.json");
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&record)
        .expect("hold the record open");
    let mut chosen = Settings::default();
    chosen.build = Some("fast".to_owned());
    chosen
        .warned_sources
        .insert("fast".to_owned(), Source::of(&build));
    let refused = Files::for_start_chosen(&updates, Some(&card(Maker::Nvidia)), &chosen, &data)
        .expect_err("a held record refuses the start");
    drop(held);
    assert_eq!(
        refused.to_string(),
        format!(
            "Another program is using \"{}\". Close it and try again.",
            record.display()
        )
    );
}

/// K-1: a build whose entry names `direct3d` starts with the package's two files in `D3D12`
/// beside its program, at the top of the release and in `bin`; Play counts the package's bytes
/// before the download.
#[test]
fn direct3d_files_of_the_listed_package_go_beside_the_program_at_the_top_and_in_bin() {
    for executable in ["run.exe", "bin/run.exe"] {
        let folder = TempDir::with_prefix("direct3d-").expect("a folder");
        let fixture = Fixture::new();
        let data = fixture.data.clone();
        let package = fixture.package(
            "direct3d",
            "620",
            direct3d_archive("d3d12 core", "the license"),
        );
        let updates = updates_with_direct3d(
            &folder.path().join("config"),
            Some(&package),
            json!([direct3d_build(executable)]),
        );
        let build = listed(&updates, "fast");
        let installed = install_entries(&data, &build, "v1", 1, &no_d3d12_archive(executable));
        let settings = chosen_settings(&build);
        let mut files =
            Files::for_start_chosen(&updates, None, &settings, &data).expect("the chosen build");
        serve_direct3d(&fixture, &mut files);
        assert_eq!(files.build, Some(installed), "{executable}");
        let held = files.direct3d.as_ref().expect("the Direct3D package");
        assert_eq!(
            (
                held.name.as_str(),
                held.version.as_str(),
                held.size,
                held.sha256
            ),
            ("direct3d", "620", package.size, package.sha256),
            "{executable}"
        );
        assert_eq!(
            still_to_download(&data, &files),
            files.sdl3.size + package.size,
            "{executable}"
        );
        assert_eq!(
            downloads(&files)
                .iter()
                .map(|(part, _)| *part)
                .collect::<Vec<_>>(),
            [Part::ControllerSupport, Part::Direct3d],
            "{executable}"
        );
        files.sdl3 = fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"]));
        let (ready, events) = fixture.prepare(&files);
        let ready = ready.expect("prepare");
        assert_eq!(ready.larp, prepared_of(&data, &build, "v1"));
        let Event::Plan(plan) = &events[0] else {
            panic!("the first event is the plan: {:?}", events[0]);
        };
        let planned = plan
            .iter()
            .find(|planned| planned.part == Part::Direct3d)
            .expect("the plan names Direct3D");
        assert_eq!(
            (
                planned.version.as_str(),
                planned.is_here,
                planned.download,
                planned.size
            ),
            ("620", false, package.size, package.size),
            "{executable}"
        );
        let parent = Path::new(executable).parent().expect("a parent");
        let core = ready.larp.join(parent).join("D3D12/D3D12Core.dll");
        let license = ready.larp.join(parent).join("D3D12/LICENSE.txt");
        assert_eq!(
            fs::read(&core).expect("the core"),
            b"d3d12 core",
            "{executable}"
        );
        assert_eq!(
            fs::read(&license).expect("the license"),
            b"the license",
            "{executable}"
        );
        let mark = fs::read_to_string(ready.larp.join(PREPARED_MARK)).expect("the mark");
        assert_eq!(
            mark.lines().nth(1).expect("the mark's second line"),
            format!(
                "{} 620 {} {}",
                sha256(b"SDL3.dll"),
                sha256(b"d3d12 core"),
                sha256(b"the license")
            ),
            "{executable}: the mark names the package's version and both files' own SHA-256"
        );
        let (again, events) = fixture.prepare(&files);
        let again = again.expect("the second prepare");
        assert_eq!(again.larp, ready.larp, "{executable}");
        let Event::Plan(plan) = &events[0] else {
            panic!("the first event is the plan: {:?}", events[0]);
        };
        let planned = plan
            .iter()
            .find(|planned| planned.part == Part::Direct3d)
            .expect("the plan names Direct3D");
        assert!(
            planned.is_here && planned.download == 0,
            "{executable}: the second plan finds it here"
        );
        assert!(
            !events.iter().any(|event| matches!(
                event,
                Event::Fetching {
                    part: Part::Direct3d,
                    ..
                }
            )),
            "{executable}: nothing is fetched again"
        );
    }
}

/// K-1: a release with a `D3D12` folder of its own keeps it, whatever the case of its name, and
/// nothing of the package is fetched.
#[test]
fn direct3d_a_release_with_its_own_folder_keeps_it_and_fetches_nothing() {
    for own in ["bin/D3D12", "bin/d3d12"] {
        let folder = TempDir::with_prefix("direct3d-own-").expect("a folder");
        let fixture = Fixture::new();
        let data = fixture.data.clone();
        let package = fixture.package(
            "direct3d",
            "620",
            direct3d_archive("the list's core", "the list's license"),
        );
        let updates = updates_with_direct3d(
            &folder.path().join("config"),
            Some(&package),
            json!([direct3d_build("bin/run.exe")]),
        );
        let build = listed(&updates, "fast");
        let mut entries = no_d3d12_archive("bin/run.exe");
        entries.push((format!("{own}/D3D12Core.dll"), b"the maker's".to_vec()));
        entries.push((
            format!("{own}/LICENSE.txt"),
            b"the maker's license".to_vec(),
        ));
        let installed = install_entries(&data, &build, "v1", 1, &entries);
        let settings = chosen_settings(&build);
        let mut files =
            Files::for_start_chosen(&updates, None, &settings, &data).expect("the chosen build");
        assert_eq!(files.build, Some(installed), "{own}");
        assert!(files.direct3d.is_none(), "{own}: nothing is fetched");
        assert!(
            !downloads(&files)
                .iter()
                .any(|(part, _)| *part == Part::Direct3d),
            "{own}: not planned"
        );
        files.sdl3 = fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"]));
        let (ready, events) = fixture.prepare(&files);
        let ready = ready.expect("prepare");
        assert_eq!(
            fs::read(ready.larp.join(own).join("D3D12Core.dll")).expect("the maker's core"),
            b"the maker's",
            "{own}"
        );
        assert_eq!(
            fs::read(ready.larp.join(own).join("LICENSE.txt")).expect("the maker's license"),
            b"the maker's license",
            "{own}"
        );
        assert!(
            !events.iter().any(|event| matches!(
                event,
                Event::Fetching {
                    part: Part::Direct3d,
                    ..
                }
            )),
            "{own}: nothing is fetched"
        );
    }
}

/// K-1: a missing or changed Direct3D 12 file is put back, and the changed one is kept aside.
#[test]
fn direct3d_a_missing_or_changed_file_is_put_back() {
    let folder = TempDir::with_prefix("direct3d-mend-").expect("a folder");
    let fixture = Fixture::new();
    let data = fixture.data.clone();
    let package = fixture.package(
        "direct3d",
        "620",
        direct3d_archive("first core", "first license"),
    );
    let updates = updates_with_direct3d(
        &folder.path().join("config"),
        Some(&package),
        json!([direct3d_build("bin/run.exe")]),
    );
    let build = listed(&updates, "fast");
    install_entries(&data, &build, "v1", 1, &no_d3d12_archive("bin/run.exe"));
    let settings = chosen_settings(&build);
    let mut files =
        Files::for_start_chosen(&updates, None, &settings, &data).expect("the chosen build");
    serve_direct3d(&fixture, &mut files);
    files.sdl3 = fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"]));
    let (ready, _) = fixture.prepare(&files);
    let ready = ready.expect("prepare");
    let core = ready.larp.join("bin/D3D12/D3D12Core.dll");
    let license = ready.larp.join("bin/D3D12/LICENSE.txt");
    assert_eq!(fs::read(&core).expect("the core"), b"first core");
    replace_file(&core, b"changed");
    fs::remove_file(&license).expect("take the license away");
    let (mended, _) = fixture.prepare(&files);
    let mended = mended.expect("the mending prepare");
    assert_eq!(fs::read(&core).expect("the core back"), b"first core");
    assert_eq!(
        fs::read(&license).expect("the license back"),
        b"first license"
    );
    assert!(mended.put_back.contains(Path::new("bin/D3D12/LICENSE.txt")));
    let held = mended
        .set_aside
        .iter()
        .next()
        .expect("the changed file kept aside");
    assert_eq!(
        fs::read(held.join("bin/D3D12/D3D12Core.dll")).expect("the changed file"),
        b"changed"
    );
}

/// K-1: a new package under the same number replaces both files on the same build version, and
/// REMOVE leaves nothing behind after the replacement too.
#[test]
fn direct3d_a_new_package_replaces_both_files_and_a_remove_leaves_nothing() {
    let folder = TempDir::with_prefix("direct3d-replace-").expect("a folder");
    let fixture = Fixture::new();
    let data = fixture.data.clone();
    let first = fixture.package(
        "direct3d",
        "620",
        direct3d_archive("first core", "first license"),
    );
    let updates = updates_with_direct3d(
        &folder.path().join("config"),
        Some(&first),
        json!([direct3d_build("bin/run.exe")]),
    );
    let build = listed(&updates, "fast");
    install_entries(&data, &build, "v1", 1, &no_d3d12_archive("bin/run.exe"));
    let settings = chosen_settings(&build);
    let mut files =
        Files::for_start_chosen(&updates, None, &settings, &data).expect("the chosen build");
    serve_direct3d(&fixture, &mut files);
    files.sdl3 = fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"]));
    let (ready, _) = fixture.prepare(&files);
    let ready = ready.expect("first prepare");
    let core = ready.larp.join("bin/D3D12/D3D12Core.dll");
    let license = ready.larp.join("bin/D3D12/LICENSE.txt");
    assert_eq!(fs::read(&core).expect("the core"), b"first core");

    let second = fixture.package(
        "direct3d",
        "620",
        direct3d_archive("second core", "second license"),
    );
    let updated = updates_with_direct3d(
        &folder.path().join("config2"),
        Some(&second),
        json!([direct3d_build("bin/run.exe")]),
    );
    let mut files2 =
        Files::for_start_chosen(&updated, None, &settings, &data).expect("the chosen build again");
    serve_direct3d(&fixture, &mut files2);
    files2.sdl3 = fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"]));
    let (replaced, _) = fixture.prepare(&files2);
    let replaced = replaced.expect("the replacement prepare");
    assert_eq!(replaced.larp, ready.larp);
    assert_eq!(fs::read(&core).expect("the new core"), b"second core");
    assert_eq!(
        fs::read(&license).expect("the new license"),
        b"second license"
    );
    let mark = fs::read_to_string(replaced.larp.join(PREPARED_MARK)).expect("the mark");
    assert_eq!(
        mark.lines().nth(1).expect("the second line"),
        format!(
            "{} 620 {} {}",
            sha256(b"SDL3.dll"),
            sha256(b"second core"),
            sha256(b"second license")
        )
    );
    builds::remove_in(&data, &build).expect("remove");
    assert!(!replaced.larp.exists());
    assert!(!replaced.larp.parent().expect("the maker folder").exists());
}

/// K-2: a wrong byte in the package ends the start like any wrong sum, and starts nothing.
#[test]
fn direct3d_a_wrong_byte_in_the_package_stops_the_start() {
    let folder = TempDir::with_prefix("direct3d-wrong-").expect("a folder");
    let fixture = Fixture::new();
    let data = fixture.data.clone();
    let package = fixture.package(
        "direct3d",
        "620",
        direct3d_archive("the core", "the license"),
    );
    let updates = updates_with_direct3d(
        &folder.path().join("config"),
        Some(&package),
        json!([direct3d_build("bin/run.exe")]),
    );
    let build = listed(&updates, "fast");
    install_entries(&data, &build, "v1", 1, &no_d3d12_archive("bin/run.exe"));
    let settings = chosen_settings(&build);
    let mut files =
        Files::for_start_chosen(&updates, None, &settings, &data).expect("the chosen build");
    serve_direct3d(&fixture, &mut files);
    files.sdl3 = fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"]));
    {
        let mut served = fixture.served.lock().expect("the served files");
        let bytes = served.get_mut("/direct3d-620").expect("the served package");
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
    }
    let (result, _) = fixture.prepare(&files);
    match result {
        Err(SetupError::Fetch {
            part,
            version,
            source,
        }) => {
            assert_eq!((part, version.as_str()), (Part::Direct3d, "620"));
            assert!(
                matches!(source, FetchError::WrongSha256 { .. }),
                "a wrong sum: {source:?}"
            );
        }
        other => panic!("a wrong byte must stop the start: {other:?}"),
    }
    let prepared = prepared_of(&data, &build, "v1");
    assert!(!prepared.join("bin/D3D12/D3D12Core.dll").exists());
    assert!(!prepared.join("bin/D3D12/LICENSE.txt").exists());
}

/// K-6: a build installed before its entry named `direct3d` gets the two files at its next start;
/// after the list drops it the record's version counts, and the files stay after a change of the
/// mods and when neither the list nor `tools` holds the package.
#[test]
fn direct3d_an_installed_build_gets_the_files_and_keeps_them_after_the_drop() {
    let folder = TempDir::with_prefix("direct3d-drop-").expect("a folder");
    let root = fs::canonicalize(folder.path()).expect("the folder exists");
    let fixture = Fixture::new();
    let data = fixture.data.clone();
    let package = fixture.package(
        "direct3d",
        "620",
        direct3d_archive("the core", "the license"),
    );
    // Installed before the list's entry named `direct3d`.
    let plain = updates_with_direct3d(
        &root.join("config0"),
        Some(&package),
        json!([build_json(
            "fast",
            "Fast",
            FAST_REPO,
            "bin/run.exe",
            &["windows"],
            &[]
        )]),
    );
    let build = listed(&plain, "fast");
    install_entries(&data, &build, "v1", 1, &no_d3d12_archive("bin/run.exe"));
    let settings = chosen_settings(&build);
    let claim = claim_in(&root, &data);
    add_mod(&root, &claim, "Mod", &[("m.asi", b"code")]);
    set_mod(&claim, "Mod", false);
    let start = |updates: &Updates| {
        let mut files =
            Files::for_start_chosen(updates, None, &settings, &data).expect("the chosen build");
        serve_direct3d(&fixture, &mut files);
        files.sdl3 = fixture.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"]));
        let (ready, _) = fixture.prepare(&files);
        let ready = ready.expect("the start");
        let installed = files.build.as_ref().expect("the build");
        builds::keep_rules(&data, installed).expect("keep the record's fields");
        ready.larp
    };
    // The entry names it now: the next start places the two files and the record keeps the version.
    let named = updates_with_direct3d(
        &root.join("config1"),
        Some(&package),
        json!([direct3d_build("bin/run.exe")]),
    );
    let ready = start(&named);
    assert_eq!(
        builds::installed(&data, &build)
            .expect("installed")
            .direct3d
            .as_deref(),
        Some("620")
    );
    let core = ready.join("bin/D3D12/D3D12Core.dll");
    let license = ready.join("bin/D3D12/LICENSE.txt");
    assert_eq!(fs::read(&core).expect("the core"), b"the core");
    assert_eq!(fs::read(&license).expect("the license"), b"the license");
    // The list drops the build and its component: the record's version counts and the package in
    // `tools` serves the two files again.
    let dropped = updates_with_direct3d(&root.join("config2"), None, json!([]));
    start(&dropped);
    assert_eq!(fs::read(&core).expect("the core"), b"the core");
    assert_eq!(fs::read(&license).expect("the license"), b"the license");
    // A change of the mods keeps them.
    set_mod(&claim, "Mod", true);
    start(&dropped);
    assert_eq!(fs::read(&core).expect("the core"), b"the core");
    assert_eq!(fs::read(&license).expect("the license"), b"the license");
    // Neither the list nor `tools` holds the package: the prepared folder keeps the two files.
    fs::remove_dir_all(data.join("tools/direct3d")).expect("take the package away");
    start(&dropped);
    assert_eq!(fs::read(&core).expect("the core"), b"the core");
    assert_eq!(fs::read(&license).expect("the license"), b"the license");
}
