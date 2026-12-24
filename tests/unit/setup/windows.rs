//! The tests of `engine::setup` on Windows that need its test door: a local server without HTTPS.
//! larp's package and `SDL3.dll` are archives of the tests' own with the layout of larp's Windows
//! FULL archives.

use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::digest;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;

use super::*;
use crate::engine::fetch::Kind;
use crate::engine::launch;
use crate::engine::list::Lists;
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
            larp: self.package(LARP_PACKAGE, version, zip(names)),
            maker: CardMaker::Nvidia,
            sdl3: self.package(SDL3_PACKAGE, "3", zip(&["SDL3.dll"])),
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
            larp: self.package(LARP_PACKAGE, "v1", pack(&COMPLETE)),
            maker: CardMaker::Nvidia,
            sdl3: self.package(SDL3_PACKAGE, "3", pack(&["SDL3.dll"])),
        }
    }
}

/// The larp folder's name for `files`: the two versions, then the first 16 digits of each
/// package's checksum.
fn folder_name(files: &Files) -> String {
    let [larp, sdl3] = [&files.larp, &files.sdl3].map(|package| package.sha256.to_string());
    format!("{}+3+{}+{}", files.larp.version, &larp[..16], &sdl3[..16])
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
            maker: CardMaker::Nvidia,
            saves: game.join("data"),
            caches: game.join("cache").join("larp-windows"),
        }
    );
    assert_eq!(
        events.first(),
        Some(&Event::Plan(vec![
            Planned {
                part: Part::Larp,
                version: "v1".to_owned(),
                download: files.larp.size,
            },
            Planned {
                part: Part::ControllerSupport,
                version: "3".to_owned(),
                download: files.sdl3.size,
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
        larp: package(LARP_PACKAGE, "v1.3.1", larp),
        maker: CardMaker::Nvidia,
        sdl3: package(SDL3_PACKAGE, "3.4.22", sdl3),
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
            Path::new("data/tools/.setup/larp").join(name)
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
            maker,
            ..fixture.repacked(changed, content)
        };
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
        (&mut personal.larp, "personal-larp"),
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
        assert_eq!(prepared_larp(&fixture.data, files), ready.larp);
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
    damaged.larp.sha256 = sha256(b"what the list names");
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
    assert_eq!(
        Files::for_start_chosen(&updates, None, Some("fast"), &Sources::default()),
        Err(FilesError::BuildNotInstalled { id: "fast".into() })
    );
    assert_eq!(
        Files::for_start_chosen(&updates, None, None, &Sources::default()),
        Err(FilesError::NoLarpForCard)
    );
    // The list's Windows releases differ by maker: a card of no maker gets none.
    let for_card = updates.with_start(None, |list, kept| {
        Files::from_list(list, &kept, &Sources::default())
    });
    assert_eq!(for_card, Err(FilesError::NoLarpForCard));
    let for_windows = updates.with_start(None, |list, kept| {
        let mut list = list.clone();
        list.larp.retain(|larp| larp.system != System::Windows);
        Files::from_list(&list, &kept, &Sources::default())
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
    stalled.larp.addresses = vec![stalling.address(&format!("{LARP_PACKAGE}-v1"))];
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
    nowhere.larp.addresses = vec![format!("http://{closed}/larp")];
    nowhere.sdl3.addresses = vec![format!("http://{closed}/sdl3")];
    let (offline, _) = fixture.prepare_with(closed, &nowhere, &Cancel::default());
    let Err(SetupError::Offline { missing, source }) = offline else {
        panic!("{offline:?}")
    };
    assert_eq!(missing, files.larp.size + files.sdl3.size);
    assert!(
        matches!(&source, FetchError::NoConnection { address, .. } if address.contains("127.0.0.1:1")),
        "{source:?}"
    );

    let mut unlike = files.clone();
    unlike.larp.sha256 = sha256(b"another file");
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
    huge.larp.unpacked_size = u64::MAX / 4;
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
