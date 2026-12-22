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
use crate::engine::list::Lists;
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

fn zip(names: &[&str]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in names {
        archive
            .start_file(*name, SimpleFileOptions::default())
            .expect("start a file");
        archive.write_all(name.as_bytes()).expect("pack a file");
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
            larp: self.package("larp", version, zip(names)),
            maker: CardMaker::Nvidia,
            sdl3: self.package("sdl3", "3", zip(&["SDL3.dll"])),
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

    fn larp_folder(&self, version: &str) -> PathBuf {
        self.data
            .join("tools")
            .join(".setup")
            .join("larp")
            .join(format!("{version}+3"))
    }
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
    let larp = fixture.larp_folder("v1");
    let game = fixture.data.join("game");
    assert_eq!(
        ready,
        Ready {
            larp_exe: larp.join("bin").join("larp.exe"),
            larp: larp.clone(),
            maker: CardMaker::Nvidia,
            saves: game.join("data"),
            caches: game.join("cache").join("larp"),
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
        assert!(!fixture.larp_folder(&version).exists(), "{version}");
    }
}

#[test]
fn the_larp_folder_before_stays_until_a_new_one_is_whole() {
    let fixture = Fixture::new();
    let first = fixture
        .prepare(&fixture.files("v1", &COMPLETE))
        .0
        .expect("the first setup");
    let before = listing(&first.larp);
    let broken: Vec<&str> = COMPLETE
        .into_iter()
        .filter(|name| !name.starts_with("Larp/bin/fsr/"))
        .collect();
    let (second, _) = fixture.prepare(&fixture.files("v2", &broken));
    assert!(
        matches!(&second, Err(SetupError::Incomplete { .. })),
        "{second:?}"
    );
    assert_eq!(listing(&first.larp), before);
    assert!(!fixture.larp_folder("v2").exists());

    // A larp folder that lost a part is built again whole, beside it, and takes its place.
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
    assert_eq!(left, ["v1+3"]);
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
        Files::for_start_chosen(&updates, None, Some("fast")),
        Err(FilesError::BuildNotInstalled { id: "fast".into() })
    );
    assert_eq!(
        Files::for_start_chosen(&updates, None, None),
        Err(FilesError::NoLarpForCard)
    );
    // The list's Windows releases differ by maker: a card of no maker gets none.
    let for_card = updates.with_start(None, |list, kept| Files::from_list(list, &kept));
    assert_eq!(for_card, Err(FilesError::NoLarpForCard));
    let for_windows = updates.with_start(None, |list, kept| {
        let mut list = list.clone();
        list.larp.retain(|larp| larp.system != System::Windows);
        Files::from_list(&list, &kept)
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
    let larp = served.get("/larp-v1").cloned().expect("larp is served");
    let half = larp.len() / 2;
    // The first answer for larp stops halfway and holds the connection; every other is whole.
    let stalling = Server::start(move |_, request, stream| {
        if request.path == "/larp-v1" && request.from.is_none() {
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
    stalled.larp.addresses = vec![stalling.address("larp-v1")];
    stalled.sdl3.addresses = vec![stalling.address("sdl3-3")];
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
        .filter(|request| request.path == "/larp-v1")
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
