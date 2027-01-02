//! The data folder's six parts: what each takes, and the clearing of the clearable ones.

#![cfg(any(target_os = "linux", windows))]

#[path = "support/minisign.rs"]
mod minisign_support;

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

use aws_lc_rs::digest;
use serde::Deserialize;
use serde_json::{Value, json};

use sixstar::engine::builds;
#[cfg(unix)]
use sixstar::engine::fetch::{self, Package};
use sixstar::engine::fetch::{Cancel, Kind, Sha256};
use sixstar::engine::launch;
use sixstar::engine::list::{Accepted, Build, Lists, System};
use sixstar::engine::setup;
use sixstar::engine::state::{DataFolder, Folders, Settings, State};
use sixstar::engine::storage::{
    self, Clearable, Cleared, Context, Error, Measured, Part, Reason, Stayed,
};
use sixstar::engine::update::{Part as UpdatePart, Updates};

const BUILT_IN: &str = include_str!("../src/engine/list/built-in.json");
/// A well-formed public key for lists the tests read as the built-in one.
const KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";

/// The maker folder of a source key: sixteen digits on Windows, all sixty-four elsewhere.
fn maker_folder(key: &str) -> String {
    let digits = if cfg!(windows) { 16 } else { 64 };
    format!("maker-{}", &key[..digits])
}

#[cfg(target_os = "linux")]
const SYSTEM_NAME: &str = "linux";
#[cfg(target_os = "linux")]
const SYSTEM: System = System::Linux;
#[cfg(windows)]
const SYSTEM_NAME: &str = "windows";
#[cfg(windows)]
const SYSTEM: System = System::Windows;

/// This system's package names below `tools/`; the other system keeps its own.
#[cfg(target_os = "linux")]
const LARP_PACKAGE: &str = "larp";
#[cfg(windows)]
const LARP_PACKAGE: &str = "larp-windows";
#[cfg(target_os = "linux")]
const SDL3_PACKAGE: &str = "sdl3";
#[cfg(windows)]
const SDL3_PACKAGE: &str = "sdl3-windows";
#[cfg(target_os = "linux")]
const LAUNCHER_PACKAGE: &str = "sixstar";
#[cfg(windows)]
const LAUNCHER_PACKAGE: &str = "sixstar-windows";
/// The other system's names for the same packages, whose records this system cannot read.
#[cfg(target_os = "linux")]
const OTHER_PACKAGES: [&str; 3] = ["larp-windows", "sdl3-windows", "sixstar-windows"];
#[cfg(windows)]
const OTHER_PACKAGES: [&str; 3] = ["larp", "sdl3", "sixstar"];

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("storage-{name}-{}-{number}", process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).expect("clear the old test folder");
        }
        fs::create_dir_all(&root).expect("make the test folder");
        Self(root)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("make the folders");
    }
    fs::write(path, bytes).expect("write the file");
}

fn sized(path: &Path, len: usize) {
    write_file(path, &vec![b'x'; len]);
}

fn entry_file(name: &str, kind: &str, size: u64) -> Value {
    json!({
        "addresses": [format!("https://files.example/{name}")],
        "size": size,
        "sha256": "00112233445566778899aabbccddeeffffeeddccbbaa99887766554433221100",
        "kind": kind,
    })
}

fn signed_list(larp_version: &str, proton_version: &str, serial: u64) -> Value {
    let mut value: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    value["serial"] = serial.into();
    value["larp"] = json!([{
        "system": SYSTEM_NAME,
        "maker": "amd",
        "version": larp_version,
        "file": entry_file("larp.zip", "zip", 120),
        "shaders_compile_again": "full",
        "test_build": false,
    }]);
    value["proton"] = json!({
        "version": proton_version,
        "files": [entry_file("proton.tar.gz", "tar.gz", 200)],
    });
    value
}

fn updates_for(folder: &Path, value: &Value) -> Updates {
    fs::create_dir_all(folder).expect("make the update folder");
    let lists = Lists::open_from(folder, KEY, &value.to_string()).expect("a list");
    Updates::start(lists, folder, None, false, |_| {}).expect("the update thread")
}

fn claim(scratch: &Scratch) -> DataFolder {
    let root = scratch.path();
    let game = root.join("game-folder");
    fs::create_dir_all(&game).expect("make the game folder");
    fs::write(game.join("game.exe"), b"MZ").expect("write the game exe");
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("data"),
    })
    .expect("open the state");
    state.settings_mut().game_folder = Some(game.clone());
    state.settings_mut().game_exe = Some(game.join("game.exe"));
    state.judge().expect("judge the data folder")
}

fn context<'a>(updates: Option<&'a Updates>, settings: &'a Settings) -> Context<'a> {
    Context {
        updates,
        card: None,
        settings,
    }
}

#[cfg(target_os = "linux")]
fn start_files(updates: &Updates, settings: &Settings, data: &Path) -> setup::Files {
    setup::Files::for_start_chosen(updates, None, settings, data).expect("the start's files")
}

#[cfg(windows)]
fn start_files(updates: &Updates, settings: &Settings, data: &Path) -> setup::Files {
    setup::Files::for_start_chosen(updates, None, settings, data).expect("the start's files")
}

#[cfg(target_os = "linux")]
fn run_setup(
    data: &DataFolder,
    files: &setup::Files,
    cancel: &Cancel,
) -> Result<setup::Ready, setup::SetupError> {
    let home = data.path().parent().map_or_else(
        || data.path().join("home"),
        |parent| parent.join("setup-home"),
    );
    fs::create_dir_all(home.join(".config/sixstar")).expect("a stand-in home");
    let host = setup::Host {
        person_home: home.clone(),
        config: home.join(".config/sixstar"),
    };
    setup::prepare(data, files, &host, cancel, &mut |_| {})
}

#[cfg(windows)]
#[expect(
    clippy::result_large_err,
    reason = "the setup test helper hands back the engine's own result"
)]
fn run_setup(
    data: &DataFolder,
    files: &setup::Files,
    cancel: &Cancel,
) -> Result<setup::Ready, setup::SetupError> {
    setup::prepare(data, files, cancel, &mut |_| {})
}

fn measure_quiet(data: &Path, context: &Context<'_>) -> Measured {
    let cancel = Cancel::default();
    storage::measure(data, context, &cancel, &mut |_| {}).expect("the measurement")
}

fn part_bytes(measured: &Measured, part: Part) -> u64 {
    measured.bytes(part)
}

struct Version {
    path: PathBuf,
    record: u64,
    files: u64,
}

impl Version {
    fn bytes(&self) -> u64 {
        self.record + self.files
    }
}

/// The record the fetch part writes beside a version's files, as a test reads it back. The fetch
/// part's own `Record` is out of a test's reach.
#[derive(Deserialize)]
struct ReadRecord {
    sha256: Sha256,
    kind: Kind,
    entries: Vec<(OsString, ReadEntry)>,
}

#[derive(Deserialize)]
enum ReadEntry {
    Folder,
    File {
        size: u64,
        sha256: Sha256,
        executable: bool,
    },
    Link {
        target: OsString,
    },
}

fn sha256_of(bytes: &[u8]) -> Sha256 {
    let sum = digest::digest(&digest::SHA256, bytes);
    let mut out = [0; 32];
    out.copy_from_slice(sum.as_ref());
    Sha256::from(out)
}

/// Writes the files of one version below `folder/files` and its record beside them as the fetch
/// part writes one, then reads the record back. Returns the bytes of the record and of the files.
fn write_version(folder: &Path, sha256: Sha256, files: &[(&str, usize)]) -> (u64, u64) {
    fs::create_dir_all(folder.join("files")).expect("make the version folder");
    let mut entries = Vec::new();
    let mut file_bytes = 0_u64;
    for &(name, len) in files {
        let content = vec![b'x'; len];
        write_file(&folder.join("files").join(name), &content);
        file_bytes += len as u64;
        entries.push(json!([
            OsString::from(name),
            {
                "File": {
                    "size": len as u64,
                    "sha256": sha256_of(&content),
                    "executable": false,
                }
            }
        ]));
    }
    let record = json!({
        "sha256": sha256,
        "kind": Kind::Zip,
        "entries": entries,
    });
    let bytes = serde_json::to_vec(&record).expect("the record as JSON");
    let read: ReadRecord = serde_json::from_slice(&bytes).expect("the record reads back");
    assert_eq!(read.sha256, sha256);
    assert_eq!(read.kind, Kind::Zip);
    assert_eq!(read.entries.len(), files.len());
    for ((name, entry), &(file, len)) in read.entries.iter().zip(files) {
        assert_eq!(name, &OsString::from(file), "an entry's name");
        match entry {
            ReadEntry::File {
                size,
                sha256: sum,
                executable,
            } => {
                assert_eq!(*size, len as u64);
                assert_eq!(*sum, sha256_of(&vec![b'x'; len]));
                assert!(!executable);
            }
            ReadEntry::Folder => panic!("a folder entry for {file}"),
            ReadEntry::Link { target } => {
                panic!("a link entry for {file} to {}", target.display());
            }
        }
    }
    fs::write(folder.join("record.json"), &bytes).expect("write the record");
    (bytes.len() as u64, file_bytes)
}

fn version(data: &Path, package: &str, version_name: &str, files: &[(&str, usize)]) -> Version {
    let folder = data.join("tools").join(package).join(version_name);
    let (record, file_bytes) = write_version(&folder, Sha256::from([0x33; 32]), files);
    Version {
        path: folder,
        record,
        files: file_bytes,
    }
}

struct Built {
    maker: PathBuf,
    slot: PathBuf,
    /// The bytes of the version's own folder, as `du` counts them.
    slot_bytes: u64,
    marker: PathBuf,
    marker_bytes: u64,
}

/// A complete installed version of `build` under its maker's folder, with its files under the
/// version's `files/`.
fn install_build(data: &Path, build: &Build, version: &str, files: &[(&str, usize)]) -> Built {
    let source = builds::Source::of(build);
    let maker = data
        .join("tools")
        .join(maker_folder(&source.key().to_string()));
    let slot = maker.join(version);
    let sha = Sha256::from([0xaa; 32]);
    let (record, file_bytes) = write_version(&slot, sha, files);
    let marker = maker.join(".installed.json");
    let installed = serde_json::to_vec(&json!({
        "source": &source,
        "version": version,
        "published": 100,
        "fraction": "",
        "alternate": false,
        "sha256": sha,
    }))
    .expect("the installed record as JSON");
    fs::write(&marker, &installed).expect("write the installed record");
    Built {
        maker,
        slot,
        slot_bytes: record + file_bytes,
        marker,
        marker_bytes: installed.len() as u64,
    }
}

fn fast_build() -> Build {
    Build {
        id: "fast".to_owned(),
        name: "Fast".to_owned(),
        line: "A build of the test's own.".to_owned(),
        repository: "https://forge.example/maker/fast".to_owned(),
        executable: "bin/run.exe".to_owned(),
        tag_prefix: None,
        tag_suffix: None,
        other_suffixes: Vec::new(),
        archive_name: None,
        archive_parts: None,
        systems: vec![SYSTEM],
        makers: Vec::new(),
        not_makers: Vec::new(),
        rules: sixstar::engine::list::Rules::default(),
        direct3d: None,
        engine: sixstar::engine::list::Engine::Larp,
    }
}

fn with_build(value: &mut Value) {
    value["builds"] = json!([{
        "id": "fast",
        "name": "Fast",
        "line": "A build of the test's own.",
        "repository": "https://forge.example/maker/fast",
        "executable": "bin/run.exe",
        "systems": [SYSTEM_NAME],
    }]);
}

#[test]
fn sizes_count_each_part_as_du_does_and_sum_the_whole_folder() {
    let scratch = Scratch::new("du");
    let data = scratch.path().join("data");
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();

    // Game data: saves, the save store, joined files, mods, helpers, used versions, and everything
    // no other part names. Two names of one file count once.
    write_file(&data.join("notes.txt"), &[b'x'; 7]);
    sized(&data.join("save-store/00000000/backups/x"), 11);
    sized(&data.join("game/data/00000000/saves/slot"), 13);
    write_file(&data.join("game/data/one"), &[b'x'; 5]);
    fs::hard_link(data.join("game/data/one"), data.join("game/data/two"))
        .expect("a file with a second name");
    sized(&data.join("game/joined/game.exe"), 3);
    sized(&data.join("tools/.mods/installed.json"), 5);
    sized(&data.join("tools/.setup/larp/prepared"), 4);
    sized(
        &data.join(format!("tools/{LARP_PACKAGE}/v1.3.1/files/bin/larp.exe")),
        101,
    );
    sized(&data.join("tools/umu/1.4.4/files/umu-run"), 103);
    sized(
        &data.join(format!("tools/{SDL3_PACKAGE}/3.4.22/files/SDL3.dll")),
        102,
    );
    sized(
        &data.join("tools/d3dcompiler/47/files/d3dcompiler_47.dll"),
        104,
    );
    sized(&data.join("tools/person/keep.bin"), 9);

    // Proton: the downloaded Proton in use, umu's runtime in use, and game/umu.
    sized(&data.join("game/umu/umu/default"), 31);
    #[cfg(target_os = "linux")]
    sized(&data.join("tools/proton/GE-Proton11-19/files/proton"), 23);
    #[cfg(target_os = "linux")]
    sized(&data.join("tools/runtime/1.4.4/files/runtime"), 29);

    sized(&data.join("game/prefix/drive_c/win.log"), 37);
    sized(&data.join("game/cache/larp/cache.bin"), 41);
    sized(&data.join("game/cache/gl-shader-cache/nv.bin"), 43);
    sized(&data.join("logs/sixstar-run-000001.log"), 47);
    sized(&data.join("logs/sixstar-setup.log"), 53);

    // Downloaded updates: an unused version, a sound one with its record, and cut work.
    let old = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 102)]);
    sized(
        &data.join(format!("tools/{LARP_PACKAGE}/.v1.4.0.work/download")),
        17,
    );
    #[cfg(target_os = "linux")]
    let old_proton = version(&data, "proton", "GE-Proton11-17", &[("files/proton", 19)]);

    let game_expected = 467_u64;
    #[cfg(target_os = "linux")]
    let proton_expected = 31 + 23 + 29;
    #[cfg(windows)]
    let proton_expected = 0;
    #[cfg(target_os = "linux")]
    let windows_folder_expected = 37;
    #[cfg(windows)]
    let windows_folder_expected = 0;
    #[cfg(target_os = "linux")]
    let updates_expected = old.bytes() + 17 + old_proton.bytes();
    // No start on Windows uses Proton or a Windows folder: what an older start left of them is
    // counted as old downloads and goes with a clear.
    #[cfg(windows)]
    let updates_expected = old.bytes() + 17 + 31 + 37;

    let context = context(Some(&updates), &settings);
    let measured = measure_quiet(&data, &context);
    assert_eq!(measured.folder, data);
    assert_eq!(
        measured
            .parts
            .iter()
            .map(|size| size.part)
            .collect::<Vec<_>>(),
        Part::ALL
    );
    assert_eq!(
        part_bytes(&measured, Part::GameData),
        game_expected,
        "game data adds up to the hand sum"
    );
    assert_eq!(part_bytes(&measured, Part::Proton), proton_expected);
    assert_eq!(
        part_bytes(&measured, Part::WindowsFolder),
        windows_folder_expected
    );
    assert_eq!(part_bytes(&measured, Part::ShaderCache), 41 + 43);
    assert_eq!(
        part_bytes(&measured, Part::DownloadedUpdates),
        updates_expected
    );
    assert_eq!(part_bytes(&measured, Part::Logs), 47 + 53);
    let total =
        game_expected + proton_expected + windows_folder_expected + 84 + updates_expected + 100;
    assert_eq!(measured.total, total);
    assert_eq!(
        measured.parts.iter().map(|size| size.bytes).sum::<u64>(),
        measured.total
    );
}

#[test]
fn a_missing_folder_reads_zero() {
    let scratch = Scratch::new("missing");
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let missing = scratch.path().join("no-such-data");
    let measured = measure_quiet(&missing, &context);
    assert_eq!(measured.total, 0);
    for &part in Part::ALL {
        assert_eq!(part_bytes(&measured, part), 0, "{part:?}");
    }

    let data = scratch.path().join("data");
    sized(&data.join("logs/sixstar-run-000001.log"), 9);
    let measured = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&measured, Part::Logs), 9);
    for &part in Part::ALL {
        if part != Part::Logs {
            assert_eq!(part_bytes(&measured, part), 0, "{part:?}");
        }
    }
    assert_eq!(measured.total, 9);
}

/// Each report is a screen the launcher draws before it answers the next click, so a folder full of
/// files makes no more of them than one that takes as long to count: ten a second, and at the end
/// the last figure of each part.
#[test]
fn measurement_reports_by_time_and_ends_with_each_parts_last_figure() {
    const FILES: usize = 3000;

    let scratch = Scratch::new("progress");
    let data = scratch.path().join("data");
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);
    let parts = [
        (Part::GameData, "game/data"),
        (Part::ShaderCache, "game/cache"),
    ];
    for (_, folder) in parts {
        for number in 0..FILES {
            sized(&data.join(folder).join(format!("f{number:04}")), 2);
        }
    }

    let cancel = Cancel::default();
    let mut reports = Vec::new();
    let started = Instant::now();
    let measured = storage::measure(&data, &context, &cancel, &mut |progress| {
        reports.push(progress);
    })
    .expect("the measurement");
    let by_time = started.elapsed().as_millis() / 100;
    assert!(
        reports.len() as u128 <= by_time + parts.len() as u128,
        "{} reports, {by_time} by time",
        reports.len()
    );
    let bytes = 2 * FILES as u64;
    assert_eq!(measured.total, 2 * bytes);
    for (part, _) in parts {
        let last = reports.iter().rfind(|progress| progress.part == part);
        assert_eq!(last.map(|progress| progress.bytes), Some(bytes), "{part:?}");
    }
    assert_eq!(
        reports.last().map(|progress| progress.total),
        Some(measured.total)
    );

    // A cancel set before the call ends it at once.
    let cancel = Cancel::default();
    cancel.cancel();
    let error = storage::measure(&data, &context, &cancel, &mut |_| {})
        .expect_err("cancelled before it started");
    assert!(matches!(error, Error::Cancelled), "{error:?}");
}

#[test]
fn each_installed_build_is_named_with_its_own_size() {
    let scratch = Scratch::new("built-build");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let build = fast_build();
    let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    with_build(&mut value);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);
    let old = version(
        &data,
        &maker_folder(&builds::Source::of(&build).key().to_string()),
        "v0",
        &[("bin/run.exe", 3)],
    );
    sized(&built.maker.join(".v2.work/download"), 7);

    let measured = measure_quiet(&data, &context);
    let game = measured
        .parts
        .iter()
        .find(|size| size.part == Part::GameData)
        .expect("game data");
    assert_eq!(
        game.builds,
        vec![storage::BuildSize {
            id: "fast".to_owned(),
            name: "Fast".to_owned(),
            version: "v1".to_owned(),
            repository: None,
            bytes: built.slot_bytes,
        }]
    );
    assert_eq!(
        part_bytes(&measured, Part::GameData),
        built.slot_bytes + built.marker_bytes
    );
    assert_eq!(
        part_bytes(&measured, Part::DownloadedUpdates),
        old.bytes() + 7
    );

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, old.bytes() + 7);
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    assert!(built.slot.join("files/bin/run.exe").is_file());
    assert!(built.marker.is_file());
    assert!(!old.path.exists());
    assert!(!built.maker.join(".v2.work").exists());

    let after = measure_quiet(&data, &context);
    let game = after
        .parts
        .iter()
        .find(|size| size.part == Part::GameData)
        .expect("game data");
    assert_eq!(game.builds.len(), 1);
    assert_eq!(game.builds[0].bytes, built.slot_bytes);
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
}

/// A damaged installed build stays installed for Storage: its row, its size under Game data and
/// its bytes stay, it is never offered as a downloaded update, and old versions still clear.
#[test]
fn a_damaged_installed_build_stays_installed_in_storage() {
    for (what, gone) in [("resized", false), ("missing", true)] {
        let scratch = Scratch::new("damaged-build");
        let data_folder = claim(&scratch);
        let data = data_folder.path().to_owned();
        let build = fast_build();
        let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
        with_build(&mut value);
        let updates = updates_for(&scratch.path().join("updates"), &value);
        let settings = Settings::default();
        let context = context(Some(&updates), &settings);

        let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);
        let old = version(
            &data,
            &maker_folder(&builds::Source::of(&build).key().to_string()),
            "v0",
            &[("bin/run.exe", 3)],
        );
        let program = built.slot.join("files/bin/run.exe");
        let slot_bytes = if gone {
            fs::remove_file(&program).expect("remove the program");
            built.slot_bytes - 4
        } else {
            fs::write(&program, b"longer").expect("write another size");
            built.slot_bytes + 2
        };
        assert!(
            builds::installed(&data, &build).is_some_and(|installed| installed.damaged),
            "{what}"
        );

        let measured = measure_quiet(&data, &context);
        let game = measured
            .parts
            .iter()
            .find(|size| size.part == Part::GameData)
            .expect("game data");
        assert_eq!(
            game.builds,
            vec![storage::BuildSize {
                id: "fast".to_owned(),
                name: "Fast".to_owned(),
                version: "v1".to_owned(),
                repository: None,
                bytes: slot_bytes,
            }],
            "{what}"
        );
        assert_eq!(
            part_bytes(&measured, Part::GameData),
            slot_bytes + built.marker_bytes,
            "{what}"
        );
        assert_eq!(
            part_bytes(&measured, Part::DownloadedUpdates),
            old.bytes(),
            "{what}"
        );

        let cleared = storage::clear(&data_folder, Clearable::DownloadedUpdates, &context)
            .expect("the clear");
        assert_eq!(
            cleared,
            Cleared {
                freed: old.bytes(),
                stayed: Vec::new(),
            },
            "{what}"
        );
        assert!(!old.path.exists(), "{what}");
        assert!(built.marker.is_file(), "{what}");
        assert!(built.slot.join("files").is_dir(), "{what}");
        assert!(
            builds::installed(&data, &build).is_some_and(|installed| installed.damaged),
            "{what}"
        );
        let after = measure_quiet(&data, &context);
        assert_eq!(
            part_bytes(&after, Part::GameData),
            slot_bytes + built.marker_bytes,
            "{what}"
        );
        assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0, "{what}");
    }
}

/// Storage measures and clears as before while the chosen build is damaged; only a start refuses
/// it.
#[test]
fn storage_measures_and_clears_while_the_chosen_build_is_damaged() {
    let scratch = Scratch::new("chosen-damaged");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let build = fast_build();
    let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    with_build(&mut value);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let mut settings = Settings::default();
    settings.build = Some("fast".to_owned());
    settings
        .warned_sources
        .insert("fast".into(), builds::Source::of(&build));
    let context = context(Some(&updates), &settings);

    let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);
    let old = version(
        &data,
        &maker_folder(&builds::Source::of(&build).key().to_string()),
        "v0",
        &[("bin/run.exe", 3)],
    );
    fs::write(built.slot.join("files/bin/run.exe"), b"longer").expect("write another size");
    let slot_bytes = built.slot_bytes + 2;
    assert_eq!(
        setup::Files::for_start_chosen(&updates, None, &settings, &data),
        Err(setup::FilesError::BuildIncomplete {
            name: "Fast".to_owned(),
        })
    );

    let measured = measure_quiet(&data, &context);
    let game = measured
        .parts
        .iter()
        .find(|size| size.part == Part::GameData)
        .expect("game data");
    assert_eq!(
        game.builds,
        vec![storage::BuildSize {
            id: "fast".to_owned(),
            name: "Fast".to_owned(),
            version: "v1".to_owned(),
            repository: None,
            bytes: slot_bytes,
        }]
    );
    assert_eq!(
        part_bytes(&measured, Part::GameData),
        slot_bytes + built.marker_bytes
    );
    assert_eq!(part_bytes(&measured, Part::DownloadedUpdates), old.bytes());

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: old.bytes(),
            stayed: Vec::new(),
        }
    );
    assert!(!old.path.exists());
    assert!(built.marker.is_file());
    assert!(built.slot.join("files/bin").is_dir());
    let after = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&after, Part::GameData),
        slot_bytes + built.marker_bytes
    );
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
}

/// Whatever the list says against the chosen build, Storage counts it as installed, by the name it
/// was installed by once the list names it no more, and clears its older version alone, also where
/// a file of the installed one is gone or its record is.
#[test]
fn storage_measures_and_clears_while_the_list_drops_the_chosen_build() {
    for (listed, reason, refused, name, without) in [
        (true, Some("malware"), true, "Fast", ""),
        (false, Some("malware"), true, "Quick", ""),
        (false, Some("broken"), true, "Quick", ""),
        (false, None, false, "Quick", ""),
        (true, Some("discontinued"), true, "Fast", "its program"),
        (false, Some("discontinued"), true, "Quick", "its program"),
        (true, Some("discontinued"), true, "Fast", "its files"),
        (false, Some("discontinued"), true, "Quick", "its files"),
    ] {
        let case = format!("{reason:?}, listed: {listed}, without {without:?}");
        let scratch = Scratch::new("chosen-dropped");
        let data_folder = claim(&scratch);
        let data = data_folder.path().to_owned();
        let build = fast_build();
        let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
        if listed {
            with_build(&mut value);
        }
        if let Some(reason) = reason {
            value["dropped"] = json!([{
                "kind": "build", "id": "fast", "repository": build.repository.as_str(),
                "reason": reason, "text": "Saves can be lost.", "versions": ["v1"],
            }]);
        }
        let updates = updates_for(&scratch.path().join("updates"), &value);
        let mut settings = Settings::default();
        settings.build = Some("fast".to_owned());
        settings
            .warned_sources
            .insert("fast".into(), builds::Source::of(&build));
        let context = context(Some(&updates), &settings);

        let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);
        let mut record: Value =
            serde_json::from_slice(&fs::read(&built.marker).expect("read the installed record"))
                .expect("the installed record as JSON");
        record["name"] = "Quick".into();
        fs::write(&built.marker, record.to_string()).expect("name the installed build");
        let maker = maker_folder(&builds::Source::of(&build).key().to_string());
        let old = version(&data, &maker, "v0", &[("bin/run.exe", 3)]);
        let program = built.slot.join("files/bin/run.exe");
        let mut bytes = Some(built.slot_bytes);
        if without == "its program" {
            fs::remove_file(&program).expect("damage the build");
            bytes = Some(built.slot_bytes - 4);
        } else if without == "its files" {
            fs::remove_dir_all(&built.slot).expect("take the build's files away");
            fs::remove_file(&built.marker).expect("take the build's record away");
            bytes = None;
        }
        let start = setup::Files::for_start_chosen(&updates, None, &settings, &data);
        assert_eq!(start.is_err(), refused, "{case}");

        let measured = measure_quiet(&data, &context);
        let mut parts = measured.parts.iter();
        let game = parts.find(|size| size.part == Part::GameData);
        let row = bytes.map(|bytes| storage::BuildSize {
            id: "fast".to_owned(),
            name: name.to_owned(),
            version: "v1".to_owned(),
            repository: None,
            bytes,
        });
        let rows: Vec<storage::BuildSize> = row.into_iter().collect();
        assert_eq!(game.expect("game data").builds, rows, "{case}");
        let cleared = storage::clear(&data_folder, Clearable::DownloadedUpdates, &context);
        assert_eq!(cleared.expect("the clear").freed, old.bytes(), "{case}");
        assert_eq!(program.is_file(), without.is_empty(), "{case}");
        assert_eq!(built.slot.is_dir(), bytes.is_some(), "{case}");
    }
}

/// A damaged larp from a repository link stays installed for Storage too: its row with its
/// repository and size stays under Game data, old versions still clear, and its version is kept.
#[cfg(target_os = "linux")]
#[test]
fn a_damaged_larp_from_a_repository_link_stays_installed_in_storage() {
    let scratch = Scratch::new("damaged-link");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    with_build(&mut value);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let forge = builds::larp_build("https://forge.example/maker/larp").expect("a repository link");
    let built = install_build(&data, &forge, "v1.3.1", &[("bin/larp.exe", 4)]);
    let old = version(
        &data,
        &format!("maker-{}", builds::Source::of(&forge).key()),
        "v0",
        &[("bin/larp.exe", 3)],
    );
    let mut settings = Settings::default();
    settings
        .own_builds
        .add("https://forge.example/maker/larp", true);
    let context = context(Some(&updates), &settings);
    fs::write(built.slot.join("files/bin/larp.exe"), b"longer").expect("write another size");
    let slot_bytes = built.slot_bytes + 2;
    assert!(builds::installed(&data, &forge).is_some_and(|installed| installed.damaged));

    let measured = measure_quiet(&data, &context);
    let game = measured
        .parts
        .iter()
        .find(|size| size.part == Part::GameData)
        .expect("game data");
    assert_eq!(
        game.builds,
        vec![storage::BuildSize {
            id: forge.id,
            name: "larp".to_owned(),
            version: "v1.3.1".to_owned(),
            repository: Some("https://forge.example/maker/larp".to_owned()),
            bytes: slot_bytes,
        }]
    );
    assert_eq!(
        part_bytes(&measured, Part::GameData),
        slot_bytes + built.marker_bytes
    );
    assert_eq!(part_bytes(&measured, Part::DownloadedUpdates), old.bytes());

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: old.bytes(),
            stayed: Vec::new(),
        }
    );
    assert!(!old.path.exists());
    assert!(built.marker.is_file());
    assert!(built.slot.join("files/bin").is_dir());
    let after = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&after, Part::GameData),
        slot_bytes + built.marker_bytes
    );
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
}

#[test]
fn clear_shader_cache_empties_only_the_cache_and_refreshes_the_size() {
    let scratch = Scratch::new("clear-cache");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let save = data.join("game/data/00000000/saves/slot");
    write_file(&save, b"save-data");
    sized(&data.join("game/joined/game.exe"), 2);
    sized(&data.join("game/cache/larp/a.bin"), 11);
    sized(&data.join("game/cache/gl-shader-cache/nv.bin"), 13);
    sized(&data.join("game/cache/build-666f6f/b"), 7);
    let log = data.join("logs/sixstar-run-000001.log");
    write_file(&log, b"log-5");
    let used = data.join(format!("tools/{LARP_PACKAGE}/v1.3.1/files/x"));
    write_file(&used, b"use");

    let before = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&before, Part::ShaderCache), 11 + 13 + 7);
    let cleared =
        storage::clear(&data_folder, Clearable::ShaderCache, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 31,
            stayed: Vec::new(),
        }
    );
    assert_eq!(
        fs::read_dir(data.join("game/cache"))
            .expect("the cache folder stays")
            .count(),
        0
    );
    assert_eq!(fs::read(&save).expect("the save stays"), b"save-data");
    assert_eq!(fs::read(&log).expect("the log stays"), b"log-5");
    assert_eq!(fs::read(&used).expect("the used version stays"), b"use");

    let after = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&after, Part::ShaderCache), 0);
    assert_eq!(after.total, before.total - 31);
    assert_eq!(
        part_bytes(&after, Part::GameData),
        part_bytes(&before, Part::GameData)
    );
    assert_eq!(part_bytes(&after, Part::Logs), 5);
}

#[test]
fn clear_logs_keeps_the_play_time_and_frame_stats_records() {
    let scratch = Scratch::new("clear-logs");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let logs = data.join("logs");
    sized(&logs.join("sixstar-run-000001.log"), 11);
    sized(&logs.join("sixstar-run-000002.log"), 13);
    sized(&logs.join("sixstar-setup.log"), 17);
    let untouched = [
        ("sixstar-run-abc.log", 19),
        ("sixstar-play-time.json", 23),
        ("sixstar-frame-stats.json", 29),
        ("sixstar-history.json", 31),
        ("sixstar-winecfg.log", 5),
        ("notes.txt", 7),
    ];
    for (name, len) in untouched {
        sized(&logs.join(name), len);
    }
    let save = data.join("game/data/00000000/saves/slot");
    write_file(&save, b"save");

    let before = measure_quiet(&data, &context);
    let cleared = storage::clear(&data_folder, Clearable::Logs, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 11 + 13 + 17,
            stayed: Vec::new(),
        }
    );
    for gone in [
        "sixstar-run-000001.log",
        "sixstar-run-000002.log",
        "sixstar-setup.log",
    ] {
        assert!(!logs.join(gone).exists(), "{gone}");
    }
    for (kept, len) in untouched {
        assert_eq!(
            fs::read(logs.join(kept)).expect("the file stays"),
            vec![b'x'; len],
            "{kept}"
        );
    }
    assert_eq!(fs::read(&save).expect("the save stays"), b"save");

    let after = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&after, Part::Logs), 19 + 23 + 29 + 31 + 5 + 7);
    assert_eq!(after.total, before.total - (11 + 13 + 17));
}

#[test]
fn clear_downloaded_updates_keeps_used_versions_and_clears_the_rest() {
    let scratch = Scratch::new("clear-updates");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let used = [
        (
            format!("tools/{LARP_PACKAGE}/v1.3.1/files/bin/larp.exe"),
            10,
        ),
        (format!("tools/{SDL3_PACKAGE}/3.4.22/files/SDL3.dll"), 11),
        ("tools/umu/1.4.4/files/umu/umu-run".to_owned(), 12),
        (
            "tools/d3dcompiler/47/files/d3dcompiler_47.dll".to_owned(),
            13,
        ),
    ];
    for (path, len) in &used {
        sized(&data.join(path), *len);
    }
    #[cfg(target_os = "linux")]
    for (path, len) in [
        ("tools/proton/GE-Proton11-19/files/proton", 14),
        ("tools/runtime/1.4.4/files/runtime", 15),
    ] {
        sized(&data.join(path), len);
    }
    let kept_files = [
        ("game/data/00000000/saves/slot", 3_u8),
        ("save-store/00000000/backups/x", 4),
        ("save-store/00000000/named/1/files/saves/slot", 12),
        ("game/cache/larp/cache", 6),
        ("logs/sixstar-run-000001.log", 7),
        ("tools/.mods/installed.json", 8),
        ("tools/.setup/larp/prepared", 9),
        ("tools/person/keep.bin", 10),
    ];
    let mut kept_bytes = Vec::new();
    for (path, len) in kept_files {
        let full = data.join(path);
        let content = vec![b'k'; len as usize];
        write_file(&full, &content);
        kept_bytes.push((full, content));
    }
    // The Windows folder of an older start: Linux keeps it, Windows has no start that uses it
    // and frees it with the old downloads.
    let prefix = data.join("game/prefix/drive_c/win");
    write_file(&prefix, &[b'k'; 5]);

    let old_larp = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 20)]);
    let old_sdl3 = version(&data, SDL3_PACKAGE, "3.4.21", &[("SDL3.dll", 21)]);
    let partial = version(&data, LARP_PACKAGE, "v1.2.0", &[("bin/larp.exe", 6)]);
    write_file(&partial.path.join("files/own.txt"), b"mine");
    let cut = data.join(format!("tools/{LARP_PACKAGE}/.v1.4.0.work/download"));
    sized(&cut, 17);
    // Files without a record: a download never leaves a version so, but a person does by hand.
    let by_hand = data.join(format!("tools/{SDL3_PACKAGE}/3.4.20/files/SDL3.dll"));
    sized(&by_hand, 23);
    #[cfg(target_os = "linux")]
    let old_proton = version(&data, "proton", "GE-Proton11-17", &[("files/proton", 22)]);

    let freed = old_larp.bytes() + old_sdl3.bytes() + partial.bytes() + 17;
    #[cfg(target_os = "linux")]
    let freed = freed + old_proton.bytes();
    #[cfg(windows)]
    let freed = freed + 5;
    let before = measure_quiet(&data, &context);
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, freed);
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);

    for (path, len) in &used {
        assert!(data.join(path).is_file(), "{path}");
        assert_eq!(fs::read(data.join(path)).expect("used").len(), *len);
    }
    #[cfg(target_os = "linux")]
    for (path, len) in [
        ("tools/proton/GE-Proton11-19/files/proton", 14),
        ("tools/runtime/1.4.4/files/runtime", 15),
    ] {
        assert!(data.join(path).is_file(), "{path}");
        assert_eq!(fs::read(data.join(path)).expect("used").len(), len);
    }
    for (full, content) in kept_bytes {
        assert_eq!(
            fs::read(&full).expect("kept"),
            content,
            "{}",
            full.display()
        );
    }
    assert!(!old_larp.path.exists());
    assert!(!old_sdl3.path.exists());
    assert!(!cut.exists());
    assert_eq!(fs::read(&by_hand).expect("no download's").len(), 23);
    #[cfg(target_os = "linux")]
    assert_eq!(
        fs::read(&prefix).expect("the Windows folder stays"),
        vec![b'k'; 5]
    );
    #[cfg(windows)]
    assert!(!prefix.exists());
    #[cfg(target_os = "linux")]
    assert!(!old_proton.path.exists());
    // A start or a download would take the version for whole under its own name.
    assert!(!partial.path.exists());
    let left = partial.path.with_file_name(".kept-1@v1.2.0");
    assert!(!left.join("files/bin/larp.exe").exists());
    assert_eq!(
        fs::read(left.join("files/own.txt")).expect("the person's file"),
        b"mine"
    );

    // What is left of it is the person's alone, and CLEAR does not offer it again.
    let after = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
    assert_eq!(
        part_bytes(&after, Part::GameData),
        part_bytes(&before, Part::GameData) + 4
    );
    assert_eq!(after.total, before.total - freed);
    let again = storage::clear(&data_folder, Clearable::DownloadedUpdates, &context)
        .expect("the second clear");
    assert_eq!(
        again,
        Cleared {
            freed: 0,
            stayed: Vec::new(),
        }
    );
    assert_eq!(
        fs::read(left.join("files/own.txt")).expect("the person's file"),
        b"mine"
    );
}

#[test]
fn clear_downloaded_updates_leaves_what_it_cannot_judge_and_reports_it_stayed() {
    let scratch = Scratch::new("unreadable-record");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let build = fast_build();
    let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    with_build(&mut value);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);

    // A record file that cannot be read: damaged bytes, and a newer SixStar's shape.
    let damaged_record = b"{ not a record";
    let damaged = data.join(format!("tools/{LARP_PACKAGE}/v1.2.8"));
    write_file(&damaged.join("files/bin/larp.exe"), &[b'x'; 10]);
    write_file(&damaged.join("record.json"), damaged_record);

    let newer_record = br#"{"format":2,"sha256":"0000000000000000000000000000000000000000000000000000000000000000","files":[]}"#;
    let newer = data.join(format!("tools/{LARP_PACKAGE}/v1.2.7"));
    write_file(&newer.join("files/bin/larp.exe"), &[b'x'; 11]);
    write_file(&newer.join("record.json"), newer_record);

    let damaged_proton_record = b"not json";
    let damaged_proton = data.join("tools/proton/GE-Proton11-10");
    write_file(&damaged_proton.join("files/proton"), &[b'x'; 7]);
    write_file(&damaged_proton.join("record.json"), damaged_proton_record);

    let damaged_build_record = b"{}";
    let damaged_build = built.maker.join("v0");
    write_file(&damaged_build.join("files/bin/run.exe"), &[b'x'; 5]);
    write_file(&damaged_build.join("record.json"), damaged_build_record);

    // A files folder without a record file: nothing says that a download made it.
    let by_hand = data.join(format!("tools/{LARP_PACKAGE}/v1.2.5"));
    write_file(&by_hand.join("files/bin/larp.exe"), &[b'x'; 13]);

    let old = version(&data, LARP_PACKAGE, "v1.2.0", &[("bin/larp.exe", 6)]);

    let before = measure_quiet(&data, &context);
    let damaged_bytes = damaged_record.len() as u64 + 10;
    let newer_bytes = newer_record.len() as u64 + 11;
    let damaged_proton_bytes = damaged_proton_record.len() as u64 + 7;
    // No start on Windows uses a Proton: a folder of that name there is counted as old downloads
    // and cleared whole, with no record to read.
    #[cfg(target_os = "linux")]
    let (proton, updates_before, freed) = (damaged_proton_bytes, old.bytes(), old.bytes());
    #[cfg(windows)]
    let (proton, updates_before, freed) = (
        0,
        old.bytes() + damaged_proton_bytes,
        old.bytes() + damaged_proton_bytes,
    );
    let damaged_build_bytes = damaged_build_record.len() as u64 + 5;
    assert_eq!(
        part_bytes(&before, Part::GameData),
        damaged_bytes
            + newer_bytes
            + damaged_build_bytes
            + built.slot_bytes
            + built.marker_bytes
            + 13
    );
    assert_eq!(part_bytes(&before, Part::Proton), proton);
    assert_eq!(part_bytes(&before, Part::DownloadedUpdates), updates_before);

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, freed);
    let mut stayed = vec![
        PathBuf::from(format!("tools/{LARP_PACKAGE}/v1.2.7")),
        PathBuf::from(format!("tools/{LARP_PACKAGE}/v1.2.8")),
        PathBuf::from(format!(
            "tools/{}/v0",
            maker_folder(&builds::Source::of(&build).key().to_string())
        )),
    ];
    if cfg!(target_os = "linux") {
        stayed.push(PathBuf::from("tools/proton/GE-Proton11-10"));
    }
    let stayed: Vec<Stayed> = stayed
        .into_iter()
        .map(|path| Stayed {
            path,
            why: Reason::UnreadableRecord,
        })
        .collect();
    assert_eq!(cleared.stayed, stayed);
    assert!(damaged.join("files/bin/larp.exe").is_file());
    assert!(newer.join("files/bin/larp.exe").is_file());
    #[cfg(target_os = "linux")]
    assert!(damaged_proton.join("files/proton").is_file());
    #[cfg(windows)]
    assert!(!damaged_proton.join("files/proton").exists());
    assert!(damaged_build.join("files/bin/run.exe").is_file());
    assert!(!old.path.exists());
    assert!(by_hand.join("files/bin/larp.exe").is_file());
    assert!(built.slot.join("files/bin/run.exe").is_file());
    assert!(built.marker.is_file());

    let after = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&after, Part::GameData),
        part_bytes(&before, Part::GameData)
    );
    assert_eq!(
        part_bytes(&after, Part::Proton),
        part_bytes(&before, Part::Proton)
    );
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
    assert_eq!(after.total, before.total - cleared.freed);
}

/// What an older start left of Proton and the Windows folder: on Linux they are those parts and
/// an old-downloads clear leaves them whole; on Windows, which has neither part, their bytes are
/// counted as old downloads, so the bar and the sum still cover the whole folder, and the clear
/// frees them.
#[test]
fn an_older_starts_proton_and_windows_folder_count_and_clear_only_where_no_part_exists() {
    let scratch = Scratch::new("older-start-parts");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);
    let leftovers = [
        ("game/data/save.bin", 10_u8),
        ("game/prefix/drive_c/win.log", 37),
        ("game/umu/umu/default", 31),
        ("tools/proton/GE-Proton11-19/files/proton", 23),
        ("tools/runtime/1.4.4/files/runtime", 29),
    ];
    for (path, len) in leftovers {
        sized(&data.join(path), usize::from(len));
    }
    let before = measure_quiet(&data, &context);
    #[cfg(target_os = "linux")]
    let (proton, folder, updates_bytes, freed) = (31 + 23 + 29, 37_u64, 0_u64, 0_u64);
    #[cfg(windows)]
    let (proton, folder, updates_bytes, freed) =
        (0_u64, 0_u64, 31 + 37 + 23 + 29, 31 + 37 + 23 + 29);
    assert_eq!(part_bytes(&before, Part::GameData), 10);
    assert_eq!(part_bytes(&before, Part::Proton), proton);
    assert_eq!(part_bytes(&before, Part::WindowsFolder), folder);
    assert_eq!(part_bytes(&before, Part::DownloadedUpdates), updates_bytes);
    assert_eq!(before.total, 10 + proton + folder + updates_bytes);

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, freed);
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    assert!(data.join("game/data/save.bin").is_file());
    for path in [
        "game/prefix/drive_c/win.log",
        "game/umu/umu/default",
        "tools/proton/GE-Proton11-19/files/proton",
        "tools/runtime/1.4.4/files/runtime",
    ] {
        let there = data.join(path).is_file();
        if cfg!(target_os = "linux") {
            assert!(there, "{path}");
        } else {
            assert!(!there, "{path}");
        }
    }
    let after = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&after, Part::GameData), 10);
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
    assert_eq!(after.total, before.total - freed);
}

/// On Windows a record another program holds open keeps the build's folder whole through a
/// clear, as one that cannot be read does.
#[cfg(windows)]
#[test]
fn clear_downloaded_updates_keeps_a_build_whose_record_is_held_open() {
    use std::os::windows::fs::OpenOptionsExt;

    let scratch = Scratch::new("held-record");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let build = fast_build();
    let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    with_build(&mut value);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);
    let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);
    let old = version(&data, LARP_PACKAGE, "v1.2.0", &[("bin/larp.exe", 6)]);
    let held = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&built.marker)
        .expect("hold the record open");
    // The wait lasts about a second (while_in_use's patience), hence this test's length.
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    drop(held);
    assert_eq!(cleared.freed, old.bytes());
    assert!(built.slot.join("files/bin/run.exe").is_file());
    assert!(built.marker.is_file());
    assert!(!old.path.exists());
}

fn pending_yes(scratch: &Scratch, old: &Value, new: &Value, parts: &[UpdatePart]) -> Updates {
    let update_folder = scratch.path().join("updates");
    fs::create_dir_all(&update_folder).expect("make the update folder");
    let key_folder = scratch.path().join("key");
    fs::create_dir_all(&key_folder).expect("make the key folder");
    minisign_support::minisign(
        &key_folder,
        &["-G", "-E", "-W", "-p", "key.pub", "-s", "key.sec"],
    );
    let public = fs::read_to_string(key_folder.join("key.pub"))
        .expect("the public key")
        .lines()
        .nth(1)
        .expect("the key line")
        .to_owned();

    let old_text = old.to_string();
    let new_text = new.to_string();
    let lists = Lists::open_from(&update_folder, &public, &old_text).expect("the old list");
    let first =
        Updates::start(lists, &update_folder, None, false, |_| {}).expect("the update thread");
    first.started().expect("the old list in use");
    drop(first);

    fs::write(key_folder.join("sixstar.json"), &new_text).expect("the list to sign");
    minisign_support::minisign(
        &key_folder,
        &["-S", "-W", "-s", "key.sec", "-m", "sixstar.json"],
    );
    let signature = fs::read(key_folder.join("sixstar.json.minisig")).expect("the signature");
    let mut lists = Lists::open_from(&update_folder, &public, &old_text).expect("the old list");
    assert_eq!(
        lists
            .accept(new_text.as_bytes(), &signature)
            .expect("the newer list"),
        Accepted::New
    );
    let updates =
        Updates::start(lists, &update_folder, None, false, |_| {}).expect("the update thread");
    for &part in parts {
        updates.say_yes(part).expect("the yes");
    }
    updates
}

#[test]
fn an_older_larp_stays_while_it_is_the_way_back() {
    let scratch = Scratch::new("way-back");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let old = signed_list("v1.3.0", "GE-Proton11-17", 10);
    let new = signed_list("v1.3.1", "GE-Proton11-17", 11);
    let updates = pending_yes(&scratch, &old, &new, &[UpdatePart::Larp]);
    let using = updates.for_start();
    assert_eq!(
        using.larp.expect("a larp").version,
        "v1.3.1",
        "the next start takes the newer larp"
    );
    assert_eq!(
        using.before.larp.expect("the way back").version,
        "v1.3.0",
        "the older larp is the way back"
    );

    let newer = version(&data, LARP_PACKAGE, "v1.3.1", &[("bin/larp.exe", 30)]);
    let way_back = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 31)]);
    let older = version(&data, LARP_PACKAGE, "v1.2.9", &[("bin/larp.exe", 32)]);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);
    let measured = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&measured, Part::GameData),
        newer.bytes() + way_back.bytes()
    );
    assert_eq!(
        part_bytes(&measured, Part::DownloadedUpdates),
        older.bytes()
    );

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, older.bytes());
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    assert!(newer.path.exists());
    assert!(way_back.path.exists(), "the way back stays");
    assert!(!older.path.exists());

    // Once the newer larp started, the older one is no start's way back any more.
    updates.started().expect("the newer larp started");
    assert!(updates.for_start().before.larp.is_none());
    let cleared = storage::clear(&data_folder, Clearable::DownloadedUpdates, &context)
        .expect("the second clear");
    assert_eq!(cleared.freed, way_back.bytes());
    assert!(newer.path.exists());
    assert!(!way_back.path.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn clearing_downloaded_updates_keeps_what_switching_back_uses() {
    let scratch = Scratch::new("switch-back");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let build = fast_build();
    let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    with_build(&mut value);
    let updates = updates_for(&scratch.path().join("updates"), &value);

    let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);
    let larp = version(&data, "larp", "v1.3.1", &[("bin/larp.exe", 10)]);
    let sdl3 = version(&data, "sdl3", "3.4.22", &[("SDL3.dll", 11)]);
    let umu = version(&data, "umu", "1.4.4", &[("umu-run", 12)]);
    let compiler = version(&data, "d3dcompiler", "47", &[("d3dcompiler_47.dll", 13)]);
    let runtime = version(&data, "runtime", "1.4.4", &[("runtime", 15)]);
    let proton = version(&data, "proton", "GE-Proton11-19", &[("proton", 14)]);
    let old_larp = version(&data, "larp", "v1.3.0", &[("bin/larp.exe", 20)]);
    let old_proton = version(&data, "proton", "GE-Proton11-17", &[("proton", 21)]);

    let mut settings = Settings::default();
    settings.build = Some("fast".to_owned());
    settings
        .warned_sources
        .insert("fast".to_owned(), builds::Source::of(&build));
    settings.proton = sixstar::engine::state::Proton::installed(scratch.path().join("own-proton"));

    let context = context(Some(&updates), &settings);
    let before = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&before, Part::GameData),
        larp.bytes()
            + sdl3.bytes()
            + umu.bytes()
            + compiler.bytes()
            + built.slot_bytes
            + built.marker_bytes
    );
    assert_eq!(
        part_bytes(&before, Part::Proton),
        proton.bytes() + runtime.bytes()
    );
    assert_eq!(
        part_bytes(&before, Part::DownloadedUpdates),
        old_larp.bytes() + old_proton.bytes()
    );

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, old_larp.bytes() + old_proton.bytes());
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);

    let kept = [
        ("the official larp", &larp),
        ("SDL3", &sdl3),
        ("umu", &umu),
        ("the shader compiler", &compiler),
        ("umu's runtime", &runtime),
        ("the recommended Proton", &proton),
    ];
    for (what, version) in kept {
        assert!(version.path.exists(), "{what} stays");
    }
    assert!(built.slot.join("files/bin/run.exe").is_file());
    assert!(!old_larp.path.exists());
    assert!(!old_proton.path.exists());

    let after = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&after, Part::GameData),
        part_bytes(&before, Part::GameData)
    );
    assert_eq!(
        part_bytes(&after, Part::Proton),
        part_bytes(&before, Part::Proton)
    );
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn the_way_back_stays_while_other_choices_are_made() {
    let scratch = Scratch::new("way-back-choices");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let mut old = signed_list("v1.3.0", "GE-Proton11-17", 10);
    let mut new = signed_list("v1.3.1", "GE-Proton11-19", 11);
    with_build(&mut old);
    with_build(&mut new);
    let updates = pending_yes(
        &scratch,
        &old,
        &new,
        &[UpdatePart::Larp, UpdatePart::Proton],
    );
    let using = updates.for_start();
    assert_eq!(using.larp.expect("a larp").version, "v1.3.1");
    assert_eq!(
        using.before.larp.expect("the larp before").version,
        "v1.3.0"
    );
    assert_eq!(using.proton.version, "GE-Proton11-19");
    assert_eq!(
        using.before.proton.expect("the Proton before").version,
        "GE-Proton11-17"
    );

    let build = fast_build();
    let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);
    let larp = version(&data, "larp", "v1.3.1", &[("bin/larp.exe", 10)]);
    let larp_back = version(&data, "larp", "v1.3.0", &[("bin/larp.exe", 11)]);
    let proton = version(&data, "proton", "GE-Proton11-19", &[("proton", 12)]);
    let proton_back = version(&data, "proton", "GE-Proton11-17", &[("proton", 13)]);
    let sdl3 = version(&data, "sdl3", "3.4.22", &[("SDL3.dll", 14)]);
    let runtime = version(&data, "runtime", "1.4.4", &[("runtime", 15)]);
    let old_larp = version(&data, "larp", "v1.2.9", &[("bin/larp.exe", 16)]);
    let old_proton = version(&data, "proton", "GE-Proton11-15", &[("proton", 17)]);

    let mut settings = Settings::default();
    settings.build = Some("fast".to_owned());
    settings
        .warned_sources
        .insert("fast".to_owned(), builds::Source::of(&build));
    settings.proton = sixstar::engine::state::Proton::installed(scratch.path().join("own-proton"));

    let context = context(Some(&updates), &settings);
    let measured = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&measured, Part::GameData),
        larp.bytes() + larp_back.bytes() + sdl3.bytes() + built.slot_bytes + built.marker_bytes
    );
    assert_eq!(
        part_bytes(&measured, Part::Proton),
        proton.bytes() + proton_back.bytes() + runtime.bytes()
    );
    assert_eq!(
        part_bytes(&measured, Part::DownloadedUpdates),
        old_larp.bytes() + old_proton.bytes()
    );

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, old_larp.bytes() + old_proton.bytes());
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    for version in [&larp, &larp_back, &proton, &proton_back, &sdl3, &runtime] {
        assert!(version.path.exists(), "{} stays", version.path.display());
    }
    assert!(built.slot.join("files/bin/run.exe").is_file());
    assert!(!old_larp.path.exists());
    assert!(!old_proton.path.exists());

    // Once the newer versions started, neither way back is a version a start or its fallback uses.
    updates.started().expect("the newer versions started");
    let cleared = storage::clear(&data_folder, Clearable::DownloadedUpdates, &context)
        .expect("the second clear");
    assert_eq!(cleared.freed, larp_back.bytes() + proton_back.bytes());
    assert!(larp.path.exists());
    assert!(proton.path.exists());
    assert!(!larp_back.path.exists());
    assert!(!proton_back.path.exists());
}

/// A link whose larp is not installed yet does not hide the builds Storage shows or stop the
/// clearing of unused downloads.
#[test]
fn a_link_not_installed_yet_keeps_storage_showing_and_clearing_the_rest() {
    let scratch = Scratch::new("link-not-installed");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let build = fast_build();
    let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    with_build(&mut value);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);
    let old_larp = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 20)]);

    let mut settings = Settings::default();
    let link_build = builds::larp_build("https://forge.example/maker/larp").expect("a link");
    settings
        .own_builds
        .add("https://forge.example/maker/larp", false);
    settings
        .own_builds
        .set_program(&link_build.id, "bin/larp.exe");
    settings.build = Some(link_build.id);
    let context = context(Some(&updates), &settings);

    let measured = measure_quiet(&data, &context);
    let game = measured
        .parts
        .iter()
        .find(|size| size.part == Part::GameData)
        .expect("game data");
    assert_eq!(
        game.builds,
        vec![storage::BuildSize {
            id: "fast".to_owned(),
            name: "Fast".to_owned(),
            version: "v1".to_owned(),
            repository: None,
            bytes: built.slot_bytes,
        }]
    );
    assert_eq!(
        part_bytes(&measured, Part::DownloadedUpdates),
        old_larp.bytes()
    );

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, old_larp.bytes());
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    assert!(built.slot.join("files/bin/run.exe").is_file());
    assert!(!old_larp.path.exists());
}

/// Two links with the same larp version give two rows a person can tell apart: each names its
/// own host, owner and repository, whether the link is set or was removed.
#[test]
fn two_links_with_one_version_are_told_apart_by_their_repositories() {
    let scratch = Scratch::new("two-links");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    with_build(&mut value);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let forge = builds::larp_build("https://forge.example/maker/larp").expect("a repository link");
    let github = builds::larp_build("https://github.com/maker/larp").expect("another link");
    let _kept = install_build(&data, &forge, "v1.3.1", &[("bin/larp.exe", 4)]);
    let _other = install_build(&data, &github, "v1.3.1", &[("bin/larp.exe", 4)]);
    let mut settings = Settings::default();
    settings
        .own_builds
        .add("https://forge.example/maker/larp", true);
    let context = context(Some(&updates), &settings);
    let measured = measure_quiet(&data, &context);
    let game = measured
        .parts
        .iter()
        .find(|size| size.part == Part::GameData)
        .expect("game data");
    let repositories: Vec<Option<&str>> = game
        .builds
        .iter()
        .map(|build| build.repository.as_deref())
        .collect();
    assert_eq!(game.builds.len(), 2, "{:?}", game.builds);
    assert!(
        repositories.contains(&Some("https://forge.example/maker/larp")),
        "{repositories:?}"
    );
    assert!(
        repositories.contains(&Some("https://github.com/maker/larp")),
        "{repositories:?}"
    );
    for build in &game.builds {
        assert_eq!(build.version, "v1.3.1");
        if build.repository.as_deref() == Some("https://forge.example/maker/larp") {
            assert_eq!(build.id, forge.id);
            assert_eq!(build.name, "larp");
        } else {
            assert_eq!(build.id, "larp");
            assert_eq!(build.name, "larp");
        }
    }
}

/// An unfinished download of a link's larp, set or removed, counts as a downloaded update and
/// clearing frees it; a folder whose record cannot be read stays whole.
#[test]
fn an_unfinished_link_download_counts_and_clears_for_the_link_set_or_removed() {
    for linked in [false, true] {
        let scratch = Scratch::new(if linked { "link-set" } else { "link-removed" });
        let data_folder = claim(&scratch);
        let data = data_folder.path().to_owned();
        let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
        let updates = updates_for(&scratch.path().join("updates"), &value);
        let mut settings = Settings::default();
        let build =
            builds::larp_build("https://forge.example/maker/larp").expect("a repository link");
        if linked {
            settings
                .own_builds
                .add("https://forge.example/maker/larp", true);
        }
        let context = context(Some(&updates), &settings);
        let maker = data
            .join("tools")
            .join(maker_folder(&builds::Source::of(&build).key().to_string()));
        sized(&maker.join(".v1.3.1.work/download"), 17);
        // A version without a record is not proven to be the launcher's own.
        sized(&maker.join("v1.3.0/files/bin/larp.exe"), 13);
        let before = measure_quiet(&data, &context);
        assert_eq!(
            part_bytes(&before, Part::DownloadedUpdates),
            17,
            "linked {linked}"
        );
        assert_eq!(part_bytes(&before, Part::GameData), 13, "linked {linked}");
        let cleared = storage::clear(&data_folder, Clearable::DownloadedUpdates, &context)
            .expect("the clear");
        assert_eq!(cleared.freed, 17, "linked {linked}");
        assert!(
            cleared.stayed.is_empty(),
            "linked {linked}: {:?}",
            cleared.stayed
        );
        assert!(!maker.join(".v1.3.1.work").exists(), "linked {linked}");
        assert!(
            maker.join("v1.3.0/files/bin/larp.exe").is_file(),
            "linked {linked}"
        );
    }

    let scratch = Scratch::new("link-unreadable");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);
    let build = builds::larp_build("https://forge.example/maker/larp").expect("a repository link");
    let maker = data
        .join("tools")
        .join(maker_folder(&builds::Source::of(&build).key().to_string()));
    let damaged = b"{ not a record";
    write_file(&maker.join(".installed.json"), damaged);
    sized(&maker.join(".v1.3.1.work/download"), 17);
    let before = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&before, Part::DownloadedUpdates), 0);
    assert_eq!(
        part_bytes(&before, Part::GameData),
        17 + damaged.len() as u64
    );
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 0,
            stayed: Vec::new(),
        }
    );
    assert!(maker.join(".v1.3.1.work/download").is_file());
    assert_eq!(
        fs::read(maker.join(".installed.json")).expect("the record stays"),
        damaged
    );
}

/// An unpacked version of an own build waiting for its program pick counts to its build and is
/// never cleared as a leftover, while the official larp's old download still clears.
#[test]
fn an_own_builds_pending_program_pick_counts_to_it_and_stays_while_clearing() {
    let scratch = Scratch::new("own-pending");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let link = "https://forge.example/maker/larp";
    let build = builds::larp_build(link).expect("a repository link");
    let source = builds::Source::of(&build);
    let mut settings = Settings::default();
    settings.own_builds.add(link, true);
    let maker = data
        .join("tools")
        .join(maker_folder(&source.key().to_string()));
    let sha = Sha256::from([0xbb; 32]);
    let (record, files) = write_version(&maker.join("v1.3.1"), sha, &[("bin/larp.exe", 4)]);
    let pending = json!({
        "source": &source,
        "name": "larp",
        "version": "v1.3.1",
        "published": 100,
        "fraction": "",
        "alternate": false,
        "sha256": sha,
        "file": "fast.zip",
        "programs": ["bin/larp.exe", "game.exe"],
    });
    fs::write(maker.join(".pending.json"), pending.to_string()).expect("write the pending record");
    let old_larp = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 20)]);
    let context = context(Some(&updates), &settings);
    let measured = measure_quiet(&data, &context);
    let game = measured
        .parts
        .iter()
        .find(|part| part.part == Part::GameData)
        .expect("game data");
    assert_eq!(game.builds.len(), 1, "{:?}", game.builds);
    assert_eq!(game.builds[0].name, "larp");
    assert_eq!(game.builds[0].version, "v1.3.1");
    assert_eq!(game.builds[0].bytes, record + files);
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, old_larp.bytes());
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    assert!(maker.join(".pending.json").is_file());
    assert!(maker.join("v1.3.1/files/bin/larp.exe").is_file());
    assert!(!old_larp.path.exists());
}

/// An update waiting for its program pick beside the version in use counts both to its build and
/// stays whole while clearing clears the unused downloads.
#[test]
fn an_update_waiting_for_its_program_counts_and_stays_while_clearing() {
    let scratch = Scratch::new("own-pending-update");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let link = "https://forge.example/maker/larp";
    let build = builds::larp_build(link).expect("a repository link");
    let source = builds::Source::of(&build);
    let mut settings = Settings::default();
    settings.own_builds.add(link, true);
    settings.own_builds.set_program(&build.id, "game.exe");
    settings.build = Some(build.id.clone());
    let maker = data
        .join("tools")
        .join(maker_folder(&source.key().to_string()));
    let installed_sha = Sha256::from([0xaa; 32]);
    let (installed_record, installed_files) =
        write_version(&maker.join("v1.3.0"), installed_sha, &[("game.exe", 4)]);
    fs::write(
        maker.join(".installed.json"),
        serde_json::to_vec(&json!({
            "source": &source,
            "name": "larp",
            "version": "v1.3.0",
            "published": 90,
            "fraction": "",
            "alternate": false,
            "sha256": installed_sha,
            "program": "game.exe",
            "file": "fast.zip",
        }))
        .expect("the installed record"),
    )
    .expect("write the installed record");
    let pending_sha = Sha256::from([0xbb; 32]);
    let (pending_record, pending_files) = write_version(
        &maker.join("v1.3.1"),
        pending_sha,
        &[("alpha.exe", 3), ("beta.exe", 3)],
    );
    fs::write(
        maker.join(".pending.json"),
        json!({
            "source": &source,
            "name": "larp",
            "version": "v1.3.1",
            "published": 100,
            "fraction": "",
            "alternate": false,
            "sha256": pending_sha,
            "file": "fast.zip",
            "programs": ["alpha.exe", "beta.exe"],
        })
        .to_string(),
    )
    .expect("write the pending record");
    let old_larp = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 20)]);
    let context = context(Some(&updates), &settings);
    let measured = measure_quiet(&data, &context);
    let game = measured
        .parts
        .iter()
        .find(|part| part.part == Part::GameData)
        .expect("game data");
    assert_eq!(game.builds.len(), 2, "{:?}", game.builds);
    assert_eq!(game.builds[0].name, "larp");
    assert_eq!(game.builds[0].version, "v1.3.0");
    assert_eq!(game.builds[0].bytes, installed_record + installed_files);
    assert_eq!(game.builds[1].name, "larp");
    assert_eq!(game.builds[1].version, "v1.3.1");
    assert_eq!(game.builds[1].bytes, pending_record + pending_files);
    assert_eq!(
        part_bytes(&measured, Part::DownloadedUpdates),
        old_larp.bytes()
    );
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, old_larp.bytes());
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    assert!(maker.join(".pending.json").is_file());
    assert!(maker.join("v1.3.1/files/alpha.exe").is_file());
    assert!(maker.join("v1.3.0/files/game.exe").is_file());
    assert!(!old_larp.path.exists());
}

/// The played own build without its yes, without its program, or not installed leaves Storage
/// counting and clearing the rest as the link did before it became an own build, and what lies
/// there of the own build itself still counts as its own.
#[test]
fn a_played_own_build_that_cannot_start_keeps_storage_showing_and_clearing_the_rest() {
    const LINK: &str = "https://forge.example/maker/larp";
    for what in ["no yes", "no program", "not installed"] {
        let scratch = Scratch::new("own-refused");
        let data_folder = claim(&scratch);
        let data = data_folder.path().to_owned();
        let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
        let updates = updates_for(&scratch.path().join("updates"), &value);
        let entry = if what == "no program" {
            builds::OwnBuild {
                repository: LINK.to_owned(),
                confirmed: true,
                file_rule: Some(builds::FileRule::Larp),
                program: None,
            }
        } else {
            builds::OwnBuild::migrated(LINK, what != "no yes").expect("the migrated entry")
        };
        let id = entry.id();
        let mut settings = Settings::default();
        assert!(settings.own_builds.add_migrated(entry));
        settings.build = Some(id);
        let files = setup::Files::for_start_chosen(&updates, None, &settings, &data);
        match (what, files) {
            ("no yes", Err(error)) => assert!(
                matches!(
                    &error,
                    setup::FilesError::BuildNotConfirmed { name }
                        if name == "larp (forge.example/maker)"
                ),
                "{what}: {error:?}"
            ),
            ("no program" | "not installed", Err(error)) => assert!(
                matches!(
                    &error,
                    setup::FilesError::BuildNotInstalled { name: Some(name), .. }
                        if name == "larp (forge.example/maker)"
                ),
                "{what}: {error:?}"
            ),
            other => panic!("{what}: {other:?}"),
        }
        let link_build = builds::larp_build(LINK).expect("the link's build");
        let source = builds::Source::of(&link_build);
        let maker = data
            .join("tools")
            .join(maker_folder(&source.key().to_string()));
        let mut own_bytes = 0;
        if what != "not installed" {
            let sha = Sha256::from([0xcc; 32]);
            let (record, file_bytes) =
                write_version(&maker.join("v1.3.1"), sha, &[("bin/larp.exe", 6)]);
            own_bytes = record + file_bytes;
            fs::write(
                maker.join(".installed.json"),
                serde_json::to_vec(&json!({
                    "source": &source,
                    "name": "larp",
                    "version": "v1.3.1",
                    "published": 100,
                    "fraction": "",
                    "alternate": false,
                    "sha256": sha,
                }))
                .expect("the installed record"),
            )
            .expect("write the installed record");
        }
        let old_larp = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 20)]);
        let context = context(Some(&updates), &settings);
        let measured = measure_quiet(&data, &context);
        let game = measured
            .parts
            .iter()
            .find(|part| part.part == Part::GameData)
            .expect("game data");
        assert_eq!(
            part_bytes(&measured, Part::DownloadedUpdates),
            old_larp.bytes(),
            "{what}"
        );
        if what == "not installed" {
            assert!(game.builds.is_empty(), "{what}: {:?}", game.builds);
        } else {
            let row = game
                .builds
                .iter()
                .find(|build| build.repository.as_deref() == Some(LINK))
                .unwrap_or_else(|| panic!("{what}: no own row among {:?}", game.builds));
            assert_eq!(row.name, "larp", "{what}");
            assert_eq!(row.version, "v1.3.1", "{what}");
            assert_eq!(row.bytes, own_bytes, "{what}");
        }
        let cleared = storage::clear(&data_folder, Clearable::DownloadedUpdates, &context)
            .unwrap_or_else(|error| panic!("{what}: the clear failed: {error}"));
        assert_eq!(cleared.freed, old_larp.bytes(), "{what}");
        assert!(cleared.stayed.is_empty(), "{what}: {:?}", cleared.stayed);
        assert!(!old_larp.path.exists(), "{what}");
        if what != "not installed" {
            assert!(
                maker.join("v1.3.1/files/bin/larp.exe").is_file(),
                "{what}: the own build's files stay"
            );
        }
    }
}

#[test]
fn clear_downloaded_updates_refuses_when_it_cannot_tell() {
    let scratch = Scratch::new("unknown-usage");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let old = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 40)]);

    let mut settings = Settings::default();
    settings.build = Some("gone".to_owned());
    let ctx = context(Some(&updates), &settings);
    let error = storage::clear(&data_folder, Clearable::DownloadedUpdates, &ctx)
        .expect_err("cannot tell what the start uses");
    assert!(matches!(error, Error::Usage(_)), "{error:?}");
    assert!(old.path.join("files/bin/larp.exe").is_file());

    let measured = measure_quiet(&data, &ctx);
    assert_eq!(part_bytes(&measured, Part::DownloadedUpdates), 0);
    assert_eq!(part_bytes(&measured, Part::GameData), old.bytes());

    let no_list = context(None, &settings);
    let error = storage::clear(&data_folder, Clearable::DownloadedUpdates, &no_list)
        .expect_err("no signed list");
    assert!(matches!(error, Error::NoList), "{error:?}");
    assert!(old.path.join("files/bin/larp.exe").is_file());
}

#[test]
fn clear_refuses_while_a_game_or_setup_holds_the_lock_and_works_after() {
    let scratch = Scratch::new("busy");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let cache = data.join("game/cache/larp/a.bin");
    sized(&cache, 11);
    let run_log = data.join("logs/sixstar-run-000001.log");
    sized(&run_log, 13);
    let setup_log = data.join("logs/sixstar-setup.log");
    sized(&setup_log, 17);
    let old = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 19)]);
    let used = data.join(format!("tools/{LARP_PACKAGE}/v1.3.1/files/x"));
    write_file(&used, b"used");

    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("game.lock"))
        .expect("open the game lock");
    lock.try_lock().expect("hold the game lock");
    assert!(launch::is_running(&data).expect("the game lock is read"));

    for part in Clearable::ALL {
        let error = storage::clear(&data_folder, part, &context).expect_err("busy");
        assert!(matches!(error, Error::Busy), "{part:?}: {error:?}");
    }
    assert!(cache.is_file());
    assert!(run_log.is_file());
    assert!(setup_log.is_file());
    assert!(old.path.join("files/bin/larp.exe").is_file());
    assert!(used.is_file());

    drop(lock);
    assert!(!launch::is_running(&data).expect("the game lock is read"));
    let setup = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("setup.lock"))
        .expect("open the setup lock");
    setup.try_lock().expect("hold the setup lock");
    let error =
        storage::clear(&data_folder, Clearable::ShaderCache, &context).expect_err("a setup runs");
    assert!(matches!(error, Error::Busy), "{error:?}");
    assert!(cache.is_file());
    drop(setup);
    let cleared = storage::clear(&data_folder, Clearable::ShaderCache, &context)
        .expect("the clear after the game");
    assert_eq!(cleared.freed, 11);
    let cleared = storage::clear(&data_folder, Clearable::Logs, &context).expect("the logs");
    assert_eq!(cleared.freed, 13 + 17);
    let cleared = storage::clear(&data_folder, Clearable::DownloadedUpdates, &context)
        .expect("the downloads");
    assert_eq!(cleared.freed, old.bytes());
    assert!(used.is_file());
}

fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("make the link");
    #[cfg(windows)]
    junction::create(target, link).expect("make the junction");
}

fn unlink_dir(link: &Path) {
    #[cfg(unix)]
    fs::remove_file(link).expect("remove the link");
    #[cfg(windows)]
    fs::remove_dir(link).expect("remove the junction");
}

#[test]
fn a_link_at_a_cache_folder_is_left_and_its_target_untouched() {
    let scratch = Scratch::new("cache-link");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let outside = scratch.path().join("outside");
    let target = outside.join("target.bin");
    write_file(&target, &[b't'; 4096]);
    fs::create_dir_all(data.join("game/cache")).expect("make the cache folder");
    let link = data.join("game/cache/larp");
    link_dir(&outside, &link);
    sized(&data.join("game/cache/z-cache/nv.bin"), 5);
    let save = data.join("game/data/00000000/saves/slot");
    write_file(&save, b"save");

    let link_len = fs::symlink_metadata(&link)
        .expect("the link's own record")
        .len();
    let measured = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&measured, Part::ShaderCache), link_len + 5);

    let cleared =
        storage::clear(&data_folder, Clearable::ShaderCache, &context).expect("the clear");
    assert_eq!(cleared.freed, 5);
    assert_eq!(
        cleared.stayed,
        vec![Stayed {
            path: PathBuf::from("game/cache/larp"),
            why: Reason::Link,
        }]
    );
    assert_eq!(
        fs::read(&target).expect("the target stays"),
        vec![b't'; 4096]
    );
    assert!(fs::symlink_metadata(&link).is_ok(), "the link stays");
    assert!(!data.join("game/cache/z-cache").exists());
    assert_eq!(fs::read(&save).expect("the save stays"), b"save");
}

#[test]
fn a_file_where_a_folder_belongs_is_left_with_its_reason() {
    let scratch = Scratch::new("not-a-folder");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let cache = data.join("game/cache");
    write_file(&cache, b"cache is a file");
    let cleared =
        storage::clear(&data_folder, Clearable::ShaderCache, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 0,
            stayed: vec![Stayed {
                path: PathBuf::from("game/cache"),
                why: Reason::NotAFolder,
            }],
        }
    );
    assert_eq!(
        fs::read(&cache).expect("the file stays"),
        b"cache is a file"
    );

    let logs = data.join("logs");
    write_file(&logs, b"logs is a file");
    let cleared = storage::clear(&data_folder, Clearable::Logs, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 0,
            stayed: vec![Stayed {
                path: PathBuf::from("logs"),
                why: Reason::NotAFolder,
            }],
        }
    );
    assert_eq!(fs::read(&logs).expect("the file stays"), b"logs is a file");

    let larp = data.join(format!("tools/{LARP_PACKAGE}"));
    write_file(&larp, b"larp is a file");
    let old = version(&data, SDL3_PACKAGE, "3.4.21", &[("SDL3.dll", 21)]);
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, old.bytes());
    assert_eq!(
        cleared.stayed,
        vec![Stayed {
            path: PathBuf::from(format!("tools/{LARP_PACKAGE}")),
            why: Reason::NotAFolder,
        }]
    );
    assert_eq!(fs::read(&larp).expect("the file stays"), b"larp is a file");
    assert!(!old.path.exists());
}

/// What keeps the cache folder from being emptied: a read-only folder on Unix, and on Windows an
/// open handle without sharing, because deleting a read-only file succeeds there.
#[cfg(unix)]
struct Unremovable;

#[cfg(unix)]
fn make_unremovable(data: &Path) -> Unremovable {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(
        data.join("game/cache/larp"),
        fs::Permissions::from_mode(0o500),
    )
    .expect("make the cache folder read-only");
    Unremovable
}

#[cfg(unix)]
fn restore_removable(data: &Path, _held: Unremovable) {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(
        data.join("game/cache/larp"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("let the cache folder be removed");
}

#[cfg(windows)]
struct Unremovable(std::fs::File);

#[cfg(windows)]
fn make_unremovable(data: &Path) -> Unremovable {
    use std::os::windows::fs::OpenOptionsExt;

    let file = data.join("game/cache/larp/cache.bin");
    let held = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .expect("open the cache file without sharing");
    Unremovable(held)
}

#[cfg(windows)]
fn restore_removable(_data: &Path, held: Unremovable) {
    let Unremovable(file) = held;
    drop(file);
}

/// On Windows the clear waits out the one-second patience for a file another program holds open,
/// so this test takes about a second there.
#[test]
fn a_read_only_cache_folder_leaves_what_it_cannot_remove_and_clears_the_rest() {
    let scratch = Scratch::new("read-only-cache");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let stuck = data.join("game/cache/larp/cache.bin");
    write_file(&stuck, &[b'c'; 7]);
    sized(&data.join("game/cache/z-cache/nv.bin"), 5);
    let save = data.join("game/data/00000000/saves/slot");
    write_file(&save, b"save");
    let held = make_unremovable(&data);

    let cleared =
        storage::clear(&data_folder, Clearable::ShaderCache, &context).expect("the clear");
    restore_removable(&data, held);
    #[cfg(unix)]
    let why = Reason::PermissionDenied;
    #[cfg(windows)]
    let why = Reason::InUse;
    assert_eq!(
        cleared,
        Cleared {
            freed: 5,
            stayed: vec![Stayed {
                path: PathBuf::from("game/cache/larp"),
                why,
            }],
        }
    );
    assert_eq!(fs::read(&stuck).expect("the file stays"), vec![b'c'; 7]);
    assert!(!data.join("game/cache/z-cache").exists());
    assert_eq!(fs::read(&save).expect("the save stays"), b"save");
}

#[test]
fn clearing_a_missing_folder_reports_zero() {
    let scratch = Scratch::new("missing-clear");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    for part in Clearable::ALL {
        let cleared = storage::clear(&data_folder, part, &context).expect("the clear");
        assert_eq!(
            cleared,
            Cleared {
                freed: 0,
                stayed: Vec::new(),
            },
            "{part:?}"
        );
    }
    assert!(!data.join("game/cache").exists());
    assert!(!data.join("logs").exists());
    assert!(!data.join("tools").exists());
}

#[test]
fn a_link_or_file_on_the_way_to_a_cleared_folder_is_refused_and_named() {
    let scratch = Scratch::new("way-link");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    // A link at `game` is not followed to a cache outside the data folder.
    let outside = scratch.path().join("outside");
    let victim = outside.join("cache/victim.bin");
    write_file(&victim, &[b'v'; 21]);
    link_dir(&outside, &data.join("game"));
    let measured = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&measured, Part::ShaderCache), 0);
    let cleared =
        storage::clear(&data_folder, Clearable::ShaderCache, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 0,
            stayed: vec![Stayed {
                path: PathBuf::from("game"),
                why: Reason::Link,
            }],
        }
    );
    assert_eq!(fs::read(&victim).expect("the target stays").len(), 21);
    assert!(
        fs::symlink_metadata(data.join("game")).is_ok(),
        "the link stays"
    );
    unlink_dir(&data.join("game"));

    // A file where `game` belongs is named too.
    write_file(&data.join("game"), b"a file");
    let cleared =
        storage::clear(&data_folder, Clearable::ShaderCache, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 0,
            stayed: vec![Stayed {
                path: PathBuf::from("game"),
                why: Reason::NotAFolder,
            }],
        }
    );
    assert_eq!(
        fs::read(data.join("game")).expect("the file stays"),
        b"a file"
    );
    fs::remove_file(data.join("game")).expect("remove the file");

    // A link at `tools` is not followed to downloads outside the data folder.
    let outside_tools = scratch.path().join("outside-tools");
    let larp_file = outside_tools.join("larp/v1.3.0/files/bin/larp.exe");
    write_file(&larp_file, &[b'l'; 9]);
    link_dir(&outside_tools, &data.join("tools"));
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 0,
            stayed: vec![Stayed {
                path: PathBuf::from("tools"),
                why: Reason::Link,
            }],
        }
    );
    assert_eq!(fs::read(&larp_file).expect("the target stays").len(), 9);
    unlink_dir(&data.join("tools"));

    // A link at `logs` is not followed to logs outside the data folder.
    let outside_logs = scratch.path().join("outside-logs");
    let log = outside_logs.join("sixstar-run-000001.log");
    write_file(&log, &[b'l'; 11]);
    link_dir(&outside_logs, &data.join("logs"));
    let cleared = storage::clear(&data_folder, Clearable::Logs, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 0,
            stayed: vec![Stayed {
                path: PathBuf::from("logs"),
                why: Reason::Link,
            }],
        }
    );
    assert_eq!(fs::read(&log).expect("the target stays").len(), 11);
    unlink_dir(&data.join("logs"));
}

#[cfg(target_os = "linux")]
fn setup_busy(error: &setup::SetupError) -> bool {
    matches!(
        error,
        setup::SetupError::Mods(sixstar::engine::mods::Error::Busy)
    )
}

#[cfg(windows)]
fn setup_busy(error: &setup::SetupError) -> bool {
    matches!(error, setup::SetupError::Busy)
}

#[test]
fn setup_and_clear_exclude_each_other_from_both_sides() {
    let scratch = Scratch::new("setup-lock");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let files = start_files(&updates, &settings, &data);
    let context = context(Some(&updates), &settings);

    // A clear holds the game lock: a setup is refused and writes no tool or game folder.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("game.lock"))
        .expect("open the game lock");
    lock.try_lock().expect("hold the game lock");
    let error = run_setup(&data_folder, &files, &Cancel::default())
        .expect_err("a setup cannot run beside a clear");
    assert!(setup_busy(&error), "{error:?}");
    assert!(!data.join("tools").exists());
    assert!(!data.join("game").exists());

    // The setup's mark stays on this judgement until it goes: a clear is refused.
    drop(lock);
    let error = storage::clear(&data_folder, Clearable::ShaderCache, &context)
        .expect_err("a clear cannot run beside a setup");
    assert!(matches!(error, Error::Busy), "{error:?}");

    // The same setup called again does not wait for the mark it already holds: once the game
    // lock is free it gets as far as its cancelled work.
    let cancel = Cancel::default();
    cancel.cancel();
    let error = run_setup(&data_folder, &files, &cancel).expect_err("cancelled");
    assert!(
        !setup_busy(&error),
        "the setup waited for itself: {error:?}"
    );
}

#[test]
fn the_launchers_own_downloads_are_downloaded_updates_and_clearable() {
    let scratch = Scratch::new("launcher-downloads");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let launcher = version(&data, LAUNCHER_PACKAGE, "v0.2.0", &[("sixstar", 61)]);
    sized(
        &data.join(format!("tools/{LAUNCHER_PACKAGE}/.v0.3.0.work/download")),
        17,
    );
    let before = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&before, Part::DownloadedUpdates),
        launcher.bytes() + 17
    );
    assert_eq!(part_bytes(&before, Part::GameData), 0);

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, launcher.bytes() + 17);
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    assert!(!launcher.path.exists());
    assert!(
        !data
            .join(format!("tools/{LAUNCHER_PACKAGE}/.v0.3.0.work"))
            .exists()
    );
    let after = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
}

#[test]
fn a_build_whose_installed_record_cannot_be_read_is_not_cleared() {
    for damaged in [b"{ not a record".as_slice(), b"{\"format\":2}".as_slice()] {
        let scratch = Scratch::new("unreadable-installed");
        let data_folder = claim(&scratch);
        let data = data_folder.path().to_owned();
        let build = fast_build();
        let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
        with_build(&mut value);
        let updates = updates_for(&scratch.path().join("updates"), &value);
        let settings = Settings::default();
        let context = context(Some(&updates), &settings);

        let built = install_build(&data, &build, "v1", &[("bin/run.exe", 4)]);
        let old = version(
            &data,
            &maker_folder(&builds::Source::of(&build).key().to_string()),
            "v0",
            &[("bin/run.exe", 3)],
        );
        fs::write(&built.marker, damaged).expect("write the damaged installed record");
        let kept = built.slot_bytes + old.bytes() + damaged.len() as u64;
        let before = measure_quiet(&data, &context);
        assert_eq!(part_bytes(&before, Part::DownloadedUpdates), 0);
        assert_eq!(part_bytes(&before, Part::GameData), kept);

        let cleared = storage::clear(&data_folder, Clearable::DownloadedUpdates, &context)
            .expect("the clear");
        assert_eq!(
            cleared,
            Cleared {
                freed: 0,
                stayed: Vec::new(),
            }
        );
        assert!(built.slot.join("files/bin/run.exe").is_file());
        assert!(old.path.join("files/bin/run.exe").is_file());
        assert_eq!(fs::read(&built.marker).expect("the record stays"), damaged);
        let after = measure_quiet(&data, &context);
        assert_eq!(part_bytes(&after, Part::GameData), kept);
        assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
    }
}

fn prepared_name(larp: &str, sdl3: &str) -> String {
    #[cfg(windows)]
    {
        format!("{larp}+{sdl3}+{}+{}", "a".repeat(16), "b".repeat(16))
    }
    #[cfg(target_os = "linux")]
    {
        format!("{larp}+{sdl3}")
    }
}

#[test]
fn an_unused_prepared_larp_folder_is_counted_and_cleared_with_its_version() {
    let scratch = Scratch::new("prepared-larp");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let old_larp = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 40)]);
    let old_sdl = version(&data, SDL3_PACKAGE, "3.4.21", &[("SDL3.dll", 5)]);
    let old_prepared = data
        .join("tools/.setup/larp")
        .join(prepared_name("v1.3.0", "3.4.21"));
    fs::create_dir_all(old_prepared.join("bin")).expect("the prepared folder");
    fs::hard_link(
        old_larp.path.join("files/bin/larp.exe"),
        old_prepared.join("bin/larp.exe"),
    )
    .expect("a hard link to larp");
    fs::hard_link(
        old_sdl.path.join("files/SDL3.dll"),
        old_prepared.join("bin/SDL3.dll"),
    )
    .expect("a hard link to SDL3");
    let bare_prepared = data
        .join("tools/.setup/larp")
        .join(prepared_name("v1.3.0", "3.4.20"));
    fs::create_dir_all(bare_prepared.join("bin")).expect("the other prepared folder");
    fs::hard_link(
        old_larp.path.join("files/bin/larp.exe"),
        bare_prepared.join("bin/larp.exe"),
    )
    .expect("a hard link to larp");
    write_file(&old_prepared.join("mods/own.asi"), &[b'm'; 7]);

    #[cfg(unix)]
    let extra = {
        let link = old_prepared.join("bin/linked.exe");
        std::os::unix::fs::symlink(old_larp.path.join("files/bin/larp.exe"), &link)
            .expect("a link to larp");
        fs::symlink_metadata(&link).expect("the link").len()
    };
    #[cfg(windows)]
    let extra = 0_u64;

    let before = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&before, Part::DownloadedUpdates),
        old_larp.bytes() + old_sdl.bytes() + extra
    );
    assert_eq!(part_bytes(&before, Part::GameData), 7);

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: old_larp.bytes() + old_sdl.bytes() + extra,
            stayed: Vec::new(),
        }
    );
    assert!(!old_larp.path.exists());
    assert!(!old_sdl.path.exists());
    // A start refuses a folder of the right name that lacks its links.
    assert!(!bare_prepared.exists());
    assert!(!old_prepared.exists());
    let left = |name: &str| {
        data.join("tools/.setup/larp")
            .join(format!(".kept-1@{name}"))
    };
    assert!(!left(&prepared_name("v1.3.0", "3.4.20")).exists());
    let kept = left(&prepared_name("v1.3.0", "3.4.21"));
    assert!(!kept.join("bin").exists());
    assert_eq!(
        fs::read(kept.join("mods/own.asi")).expect("the person's file stays"),
        vec![b'm'; 7]
    );
    let after = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
    assert_eq!(part_bytes(&after, Part::GameData), 7);
    assert_eq!(before.total - after.total, cleared.freed);
}

/// larp's own `options.ini` at the top of an unused prepared larp folder goes with its version,
/// while bytes other than the release's `options.example.ini` are a person's and keep the folder.
#[test]
fn larp_options_in_an_unused_prepared_folder_go_with_its_version_while_other_bytes_stay() {
    for persons in [false, true] {
        let scratch = Scratch::new(if persons {
            "prepared-larp-options-person"
        } else {
            "prepared-larp-options"
        });
        let data_folder = claim(&scratch);
        let data = data_folder.path().to_owned();
        let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
        let updates = updates_for(&scratch.path().join("updates"), &value);
        let settings = Settings::default();
        let context = context(Some(&updates), &settings);
        let old_larp = version(
            &data,
            LARP_PACKAGE,
            "v1.3.0",
            &[("bin/larp.exe", 40), ("options.example.ini", 12)],
        );
        let old_sdl = version(&data, SDL3_PACKAGE, "3.4.21", &[("SDL3.dll", 5)]);
        let name = prepared_name("v1.3.0", "3.4.21");
        let prepared = data.join("tools/.setup/larp").join(&name);
        fs::create_dir_all(prepared.join("bin")).expect("the prepared folder");
        fs::hard_link(
            old_larp.path.join("files/bin/larp.exe"),
            prepared.join("bin/larp.exe"),
        )
        .expect("a hard link to larp");
        fs::hard_link(
            old_sdl.path.join("files/SDL3.dll"),
            prepared.join("bin/SDL3.dll"),
        )
        .expect("a hard link to SDL3");
        let options = if persons {
            vec![b'y'; 12]
        } else {
            vec![b'x'; 12]
        };
        fs::write(prepared.join("options.ini"), &options).expect("larp's or the person's file");

        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
        assert!(!old_larp.path.exists());
        let kept = data
            .join("tools/.setup/larp")
            .join(format!(".kept-1@{name}"));
        assert_eq!(
            kept.exists(),
            persons,
            "the prepared folder after the clear, person's: {persons}"
        );
        assert_eq!(
            fs::read(kept.join("options.ini")).ok().as_deref(),
            persons.then_some(options.as_slice()),
            "options.ini after the clear, person's: {persons}"
        );
    }
}

/// The two systems' packages in one data folder: this system's unused version is under downloaded
/// updates and is cleared; the other system's larp, SDL3 and launcher folders, whose records this
/// system cannot read, stay game data, are neither offered nor named for clearing, and keep every
/// byte.
#[test]
fn a_shared_data_folder_keeps_the_other_systems_packages() {
    let scratch = Scratch::new("both-systems");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);
    let files = start_files(&updates, &settings, &data);
    #[cfg(target_os = "linux")]
    let larp = &files.larp;
    #[cfg(windows)]
    let larp = files.larp.as_ref().expect("the official larp's package");
    assert_eq!(larp.name, LARP_PACKAGE);
    assert!(!OTHER_PACKAGES.contains(&larp.name.as_str()));
    let old_ours = version(&data, &larp.name, "v1.2.0", &[("bin/larp.exe", 30)]);
    let name = if cfg!(windows) {
        // A Linux record: `{"Unix":[bytes]}`, which Windows cannot read.
        json!({"Unix": "bin/larp.exe".bytes().collect::<Vec<u8>>()})
    } else {
        // A Windows record: `{"Windows":[utf16 units]}`, which Linux cannot read.
        json!({"Windows": "bin/larp.exe".encode_utf16().collect::<Vec<u16>>()})
    };
    let foreign_prepared_name = if cfg!(windows) {
        "v1.2.0+3.4.20"
    } else {
        "v1.2.0+3.4.20+0123456789abcdef+fedcba9876543210"
    };
    let foreign_prepared_file = data
        .join("tools/.setup/larp")
        .join(foreign_prepared_name)
        .join("bin/larp.exe");
    write_file(&foreign_prepared_file, b"prepared");
    let mut foreign_bytes_total = 8_u64;
    let mut foreign = Vec::new();
    for theirs in OTHER_PACKAGES {
        let folder = data.join("tools").join(theirs).join("v1.2.0");
        let file = folder.join("files/bin/larp.exe");
        let bytes = vec![b'f'; 40];
        write_file(&file, &bytes);
        let record = json!({
            "sha256": Sha256::from([0x44; 32]),
            "kind": Kind::Zip,
            "entries": [[name.clone(), {"File": {"size": 40, "sha256": sha256_of(&bytes), "executable": false}}]],
        })
        .to_string();
        let record_path = folder.join("record.json");
        fs::write(&record_path, &record).expect("write the other system's record");
        foreign_bytes_total += 40 + record.len() as u64;
        foreign.push((file, bytes, record_path, record));
    }

    let before = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&before, Part::DownloadedUpdates),
        old_ours.bytes()
    );
    assert_eq!(part_bytes(&before, Part::GameData), foreign_bytes_total);
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: old_ours.bytes(),
            stayed: Vec::new(),
        }
    );
    assert!(!old_ours.path.exists());
    assert_eq!(
        fs::read(&foreign_prepared_file).expect("the other system's prepared folder"),
        b"prepared"
    );
    for (file, bytes, record_path, record) in foreign {
        assert_eq!(fs::read(&file).expect("the other system's file"), bytes);
        assert_eq!(
            fs::read_to_string(&record_path).expect("the other system's record"),
            record
        );
    }
}

/// The work of a cut-off download goes. A version the download had replaced lies there too after a
/// stop, with what a person put into it, or as the only copy of a version a start needs.
#[test]
fn a_cut_off_download_goes_and_a_replaced_version_in_its_work_does_not() {
    let scratch = Scratch::new("work");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);
    let sha = Sha256::from([0x33; 32]);
    let larp = data.join("tools").join(LARP_PACKAGE);

    let cut = larp.join(".v1.2.5.work");
    sized(&cut.join("new/files/bin/larp.exe"), 13);
    sized(&cut.join("download"), 17);
    sized(&cut.join("source.json"), 5);
    let replaced = larp.join(".v1.2.0.work");
    let (record, files) = write_version(&replaced.join("new"), sha, &[("bin/larp.exe", 6)]);
    write_file(&replaced.join("new/files/own.asi"), b"mine");
    // From between the two renames of a switch.
    let (kept_record, kept_files) =
        write_version(&larp.join(".v1.3.1.work/old"), sha, &[("bin/larp.exe", 8)]);
    let odd = larp.join(".v1.1.0.work/notes.txt");
    write_file(&odd, b"a note");

    let before = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&before, Part::GameData), 6, "the note alone");
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 13 + 17 + 5 + record + files,
            stayed: Vec::new(),
        }
    );
    assert!(!cut.exists());
    assert!(!replaced.exists());
    let left = larp.join(".kept-1@v1.2.0/files");
    assert_eq!(
        fs::read(left.join("own.asi")).expect("the person's file"),
        b"mine"
    );
    assert!(!left.join("bin").exists());
    assert_eq!(
        fs::read(larp.join("v1.3.1/files/bin/larp.exe"))
            .expect("the version the next start uses")
            .len(),
        8
    );
    assert_eq!(fs::read(&odd).expect("the note"), b"a note");

    let after = measure_quiet(&data, &context);
    assert_eq!(part_bytes(&after, Part::DownloadedUpdates), 0);
    assert_eq!(
        part_bytes(&after, Part::GameData),
        6 + 4 + kept_record + kept_files
    );
}

/// A person can put a file of their own over one of an old version: it is no longer what the record
/// names, also when it has the same length.
#[test]
fn a_file_a_person_put_over_a_versions_own_outlives_a_clear() {
    let scratch = Scratch::new("changed-file");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let old = version(
        &data,
        LARP_PACKAGE,
        "v1.3.0",
        &[
            ("longer.dll", 4),
            ("same-length.ini", 4),
            ("touched.dll", 4),
        ],
    );
    let files = old.path.join("files");
    write_file(&files.join("longer.dll"), b"longer than it was");
    write_file(&files.join("same-length.ini"), b"mine");
    for later in ["same-length.ini", "touched.dll"] {
        OpenOptions::new()
            .write(true)
            .open(files.join(later))
            .and_then(|file| file.set_modified(SystemTime::now() + Duration::from_secs(60)))
            .expect("a later time");
    }

    storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");

    let mut left: Vec<(OsString, Vec<u8>)> =
        fs::read_dir(data.join(format!("tools/{LARP_PACKAGE}/.kept-1@v1.3.0/files")))
            .expect("what is left")
            .map(|entry| {
                let entry = entry.expect("an entry");
                let bytes = fs::read(entry.path()).expect("its bytes");
                (entry.file_name(), bytes)
            })
            .collect();
    left.sort();
    assert_eq!(
        left,
        [
            ("longer.dll".into(), b"longer than it was".to_vec()),
            ("same-length.ini".into(), b"mine".to_vec()),
        ]
    );
}

/// A clear that cannot finish: whatever is left has lost the name a start or a download looks for,
/// and the next clear goes on with it.
#[cfg(unix)]
#[test]
fn a_clear_that_stops_partway_leaves_nothing_half_under_a_name_a_start_uses() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = Scratch::new("stopped");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);
    let mode = |path: &Path, mode: u32| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set the mode");
    };

    let old = version(&data, "larp", "v1.3.0", &[("bin/larp.exe", 40)]);
    let package = Package {
        name: "larp".to_owned(),
        version: "v1.3.0".to_owned(),
        addresses: vec!["https://files.example/larp.zip".to_owned()],
        size: 120,
        sha256: Sha256::from([0x33; 32]),
        kind: Kind::Zip,
        unpacked_size: 0,
    };
    assert!(fetch::is_complete(&data, &package), "whole before");
    let name = prepared_name("v1.3.0", "3.4.21");
    let prepared = data.join("tools/.setup/larp").join(&name);
    fs::create_dir_all(prepared.join("bin")).expect("the prepared folder");
    symlink(
        old.path.join("files/bin/larp.exe"),
        prepared.join("bin/larp.exe"),
    )
    .expect("a link to larp");
    mode(&old.path.join("files/bin"), 0o500);
    mode(&prepared.join("bin"), 0o500);
    let before = measure_quiet(&data, &context);

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");

    let (half, half_prepared) = (
        old.path.with_file_name(".kept-1@v1.3.0"),
        prepared.with_file_name(format!(".kept-1@{name}")),
    );
    mode(&half.join("files/bin"), 0o755);
    mode(&half_prepared.join("bin"), 0o755);
    assert_eq!(cleared.freed, 0);
    assert_eq!(
        cleared.stayed,
        [half_prepared.join("bin/larp.exe"), half.clone(),].map(|path| Stayed {
            path: path
                .strip_prefix(&data)
                .expect("below the data folder")
                .to_owned(),
            why: Reason::PermissionDenied,
        })
    );
    assert!(!fetch::is_complete(&data, &package), "half and taken");
    assert!(!old.path.exists());
    assert!(!prepared.exists());
    let still = measure_quiet(&data, &context);
    assert_eq!(
        part_bytes(&still, Part::DownloadedUpdates),
        part_bytes(&before, Part::DownloadedUpdates)
    );

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the rest");
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    assert!(!half.exists());
    assert!(!half_prepared.exists());
    assert_eq!(measure_quiet(&data, &context).total, 0);
}

/// Where a drive cannot exchange two folders, a stopped setup leaves larp's folder under another
/// name, which only a note beside it tells, and the next start refuses to go on without it.
#[cfg(target_os = "linux")]
#[test]
fn a_larp_folder_a_stopped_setup_still_needs_is_not_cleared() {
    let scratch = Scratch::new("switching");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let used = version(&data, "larp", "v1.3.1", &[("bin/larp.exe", 40)]);
    let folders = data.join("tools/.setup/larp");
    let link = folders.join(".prior-a1b2c3/bin/larp.exe");
    fs::create_dir_all(link.parent().expect("a folder")).expect("the folder set aside");
    std::os::unix::fs::symlink(used.path.join("files/bin/larp.exe"), &link)
        .expect("a link to larp");
    let note = folders.join(".v1.3.1+3.4.22.pending");
    write_file(&note, b"{}");

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, 0);
    assert!(
        fs::symlink_metadata(&link).is_ok(),
        "the start's own folder"
    );

    // Without a note it is what an old switch left behind.
    fs::remove_file(&note).expect("the next start ends the switch");
    storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert!(!folders.join(".prior-a1b2c3").exists());
}

/// Steam lists a Proton through a link, and a person can link one that SixStar downloaded.
#[cfg(target_os = "linux")]
#[test]
fn a_chosen_installed_proton_inside_the_data_folder_stays() {
    let scratch = Scratch::new("own-proton");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);

    let chosen = version(&data, "proton", "GE-Proton11-17", &[("GE/proton", 21)]);
    let older = version(&data, "proton", "GE-Proton11-15", &[("GE/proton", 22)]);
    let link = scratch.path().join("compatibilitytools.d/GE-Proton11-17");
    fs::create_dir_all(link.parent().expect("a folder")).expect("Steam's folder");
    link_dir(&chosen.path.join("files/GE"), &link);
    let mut settings = Settings::default();
    // As the Proton page keeps the choice.
    settings.proton = sixstar::engine::state::Proton::installed(
        fs::canonicalize(&link).expect("where the link leads"),
    );
    let ctx = context(Some(&updates), &settings);

    let before = measure_quiet(&data, &ctx);
    assert_eq!(part_bytes(&before, Part::Proton), chosen.bytes());
    assert_eq!(part_bytes(&before, Part::DownloadedUpdates), older.bytes());
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &ctx).expect("the clear");
    assert_eq!(cleared.freed, older.bytes());
    assert!(chosen.path.join("files/GE/proton").is_file());

    // Once another is chosen it is an old version as any other.
    let settings = Settings::default();
    let ctx = context(Some(&updates), &settings);
    storage::clear(&data_folder, Clearable::DownloadedUpdates, &ctx).expect("the second clear");
    assert!(!chosen.path.exists());
}

#[test]
fn freed_bytes_are_only_what_no_other_name_holds() {
    let scratch = Scratch::new("hard-link-freed");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let save = data.join("game/data/save.bin");
    write_file(&save, &[b's'; 8]);
    let shared = data.join("game/cache/shared.bin");
    fs::create_dir_all(shared.parent().expect("the cache folder")).expect("make the cache");
    fs::hard_link(&save, &shared).expect("a second name of the save");
    sized(&data.join("game/cache/alone.bin"), 5);

    let cleared =
        storage::clear(&data_folder, Clearable::ShaderCache, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 5,
            stayed: Vec::new(),
        }
    );
    assert_eq!(fs::read(&save).expect("the save stays"), vec![b's'; 8]);
    assert!(!shared.exists());
}

#[test]
fn a_link_or_folder_in_place_of_run_logs_and_version_files_stays_and_is_named() {
    let scratch = Scratch::new("stayed-entries");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    let logs = data.join("logs");
    sized(&logs.join("sixstar-run-000001.log"), 11);
    sized(&logs.join("sixstar-setup.log"), 13);
    let outside = scratch.path().join("outside");
    write_file(&outside.join("keep.bin"), &[b'k'; 9]);
    let linked_log = logs.join("sixstar-run-000002.log");
    link_dir(&outside, &linked_log);
    fs::create_dir_all(logs.join("sixstar-run-000003.log")).expect("a folder in a run log's place");
    let cleared = storage::clear(&data_folder, Clearable::Logs, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 11 + 13,
            stayed: vec![
                Stayed {
                    path: PathBuf::from("logs/sixstar-run-000002.log"),
                    why: Reason::Link,
                },
                Stayed {
                    path: PathBuf::from("logs/sixstar-run-000003.log"),
                    why: Reason::NotAFile,
                },
            ],
        }
    );
    assert_eq!(
        fs::read(outside.join("keep.bin"))
            .expect("the target stays")
            .len(),
        9
    );
    assert!(!logs.join("sixstar-run-000001.log").exists());
    assert!(!logs.join("sixstar-setup.log").exists());

    let old_larp = version(&data, LARP_PACKAGE, "v1.3.0", &[("bin/larp.exe", 20)]);
    let outside_files = scratch.path().join("outside-files");
    write_file(&outside_files.join("bin/larp.exe"), &[b'x'; 20]);
    fs::remove_dir_all(old_larp.path.join("files")).expect("remove the version's files folder");
    link_dir(&outside_files, &old_larp.path.join("files"));
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 0,
            stayed: vec![Stayed {
                path: PathBuf::from(format!("tools/{LARP_PACKAGE}/v1.3.0/files")),
                why: Reason::Link,
            }],
        }
    );
    assert_eq!(
        fs::read(outside_files.join("bin/larp.exe")).expect("the target stays"),
        vec![b'x'; 20]
    );
    assert!(old_larp.path.join("record.json").is_file());
    unlink_dir(&old_larp.path.join("files"));

    write_file(&old_larp.path.join("files"), b"not a folder");
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(
        cleared,
        Cleared {
            freed: 0,
            stayed: vec![Stayed {
                path: PathBuf::from(format!("tools/{LARP_PACKAGE}/v1.3.0/files")),
                why: Reason::NotAFolder,
            }],
        }
    );
    assert_eq!(
        fs::read(old_larp.path.join("files")).expect("the file stays"),
        b"not a folder"
    );
}

/// The own build has a version `v1` in use when `installed`, and a version `v2` waiting for its
/// program pick; clears downloaded updates and gives whether each version stayed.
fn own_versions_after_clearing(
    scratch: &str,
    installed: bool,
    damaged_record: bool,
    entry: &Value,
) -> (bool, bool) {
    const LINK: &str = "https://forge.example/maker/larp";
    let scratch = Scratch::new(scratch);
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let build = builds::larp_build(LINK).expect("a link");
    let source = builds::Source::of(&build);
    let settings: Settings = serde_json::from_value(json!({
        "version": 1,
        "build": build.id,
        "own_builds": [entry],
    }))
    .expect("settings");
    let maker = data
        .join("tools")
        .join(maker_folder(&source.key().to_string()));
    if installed {
        let sha = Sha256::from([0xaa; 32]);
        write_version(&maker.join("v1"), sha, &[("bin/larp.exe", 4)]);
        let mut record = json!({
            "source": &source,
            "name": "larp",
            "version": "v1",
            "published": 90,
            "fraction": "",
            "alternate": false,
            "sha256": sha,
            "program": "bin/larp.exe",
            "file": "fast.zip",
        });
        if damaged_record {
            record["from_a_newer_sixstar"] = json!(1);
        }
        fs::write(maker.join(".installed.json"), record.to_string()).expect("record");
    }
    let sha = Sha256::from([0xbb; 32]);
    write_version(&maker.join("v2"), sha, &[("alpha.exe", 3), ("beta.exe", 3)]);
    fs::write(
        maker.join(".pending.json"),
        json!({
            "source": &source,
            "name": "larp",
            "version": "v2",
            "published": 100,
            "fraction": "",
            "alternate": false,
            "sha256": sha,
            "file": "fast.zip",
            "programs": ["alpha.exe", "beta.exe"],
        })
        .to_string(),
    )
    .expect("pending");
    let set = data.join("game/saves-builds/keep/me");
    write_file(&set, b"save");
    let context = context(Some(&updates), &settings);
    drop(storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear"));
    assert_eq!(fs::read(&set).expect("the save"), b"save");
    (
        maker.join("v1/files/bin/larp.exe").is_file(),
        maker.join("v2/files/alpha.exe").is_file(),
    )
}

/// Storage clears neither an own build's version in use nor the one waiting for its program pick
/// when the settings entry or the installed record cannot be read.
#[test]
fn clearing_downloaded_updates_keeps_an_own_builds_installed_and_waiting_versions() {
    let good = json!({
        "repository": "https://forge.example/maker/larp",
        "confirmed": true,
        "program": "bin/larp.exe",
    });
    let newer = json!({
        "repository": "https://forge.example/maker/larp",
        "confirmed": true,
        "program": "bin/larp.exe",
        "later": 1,
    });
    for (case, what, installed, damaged, entry) in [
        (0, "control", true, false, &good),
        (1, "record not readable", true, true, &good),
        (2, "entry not readable", true, false, &newer),
        (
            3,
            "entry not readable, nothing installed",
            false,
            false,
            &newer,
        ),
        (4, "entry and record not readable", true, true, &newer),
    ] {
        let (in_use, waiting) =
            own_versions_after_clearing(&format!("own-{case}"), installed, damaged, entry);
        assert_eq!(
            (in_use, waiting),
            (installed, true),
            "{what}: the version in use and the waiting one stay"
        );
    }
}

/// MW-5: clearing an old official larp folder that holds SixStar's junction in Storage removes the
/// junction by itself and leaves `game\mods-windows`, the store and a settings file the game wrote
/// with their bytes, as clearing the caches does.
#[cfg(windows)]
#[test]
fn clearing_an_old_larp_folder_and_the_caches_with_a_mod_on_keeps_the_games_mods() {
    let scratch = Scratch::new("mods-clear");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let settings = Settings::default();
    let context = context(Some(&updates), &settings);

    // The larp in use, an old larp version, and the old version's prepared start folder.
    version(&data, LARP_PACKAGE, "v1.3.1", &[("bin/larp.exe", 8)]);
    let old = version(&data, LARP_PACKAGE, "v1.2.0", &[("bin/larp.exe", 6)]);
    let old_sdl = version(&data, SDL3_PACKAGE, "3.4.22", &[("SDL3.dll", 4)]);
    let prepared = data.join("tools/.setup/larp/v1.2.0+3.4.22+aaaaaaaaaaaaaaaa+bbbbbbbbbbbbbbbb");
    fs::create_dir_all(prepared.join("bin")).expect("the prepared folder's bin");
    fs::hard_link(
        old.path.join("files/bin/larp.exe"),
        prepared.join("bin/larp.exe"),
    )
    .expect("link larp's program");
    fs::hard_link(
        old_sdl.path.join("files/SDL3.dll"),
        prepared.join("bin/SDL3.dll"),
    )
    .expect("link SDL3.dll");

    // A mod is on: game\mods-windows holds its code and a settings file the game wrote, the
    // junction beside the old start folder leads to it, and the store holds the package.
    let game_mods = data.join("game/mods-windows");
    write_file(&game_mods.join("m.asi"), b"code");
    write_file(&game_mods.join("m/settings.ini"), b"set");
    link_dir(&game_mods, &prepared.join("bin/mods"));
    let store = data.join("tools/.mods-windows");
    write_file(&store.join("installed.json"), b"{}");
    write_file(&store.join("pkg-1/m.asi"), b"code");

    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert!(cleared.stayed.is_empty(), "{:?}", cleared.stayed);
    assert!(
        !prepared.exists(),
        "the old start folder goes with its junction"
    );
    assert!(
        fs::read_dir(prepared.parent().expect("the larp folder"))
            .expect("list the prepared larp folders")
            .next()
            .is_none(),
        "a leftover stays in tools\\.setup\\larp"
    );
    assert!(!old.path.exists());
    assert_eq!(
        fs::read(game_mods.join("m.asi")).expect("the mod's code"),
        b"code"
    );
    assert_eq!(
        fs::read(game_mods.join("m/settings.ini")).expect("the game's settings"),
        b"set"
    );
    assert_eq!(
        fs::read(store.join("installed.json")).expect("the records"),
        b"{}"
    );
    assert_eq!(
        fs::read(store.join("pkg-1/m.asi")).expect("the package"),
        b"code"
    );

    write_file(&data.join("game/cache/larp/a.bin"), b"cache");
    let cleared = storage::clear(&data_folder, Clearable::ShaderCache, &context).expect("caches");
    assert_eq!(cleared.freed, 5);
    assert_eq!(
        fs::read(game_mods.join("m.asi")).expect("the mod's code"),
        b"code"
    );
    assert_eq!(
        fs::read(game_mods.join("m/settings.ini")).expect("the game's settings"),
        b"set"
    );
}

/// K-1: the `direct3d` package of the chosen build counts as used game data and a clear keeps it.
#[cfg(windows)]
#[test]
fn the_direct3d_package_of_the_chosen_build_counts_and_stays_while_clearing() {
    let scratch = Scratch::new("direct3d");
    let data_folder = claim(&scratch);
    let data = data_folder.path().to_owned();
    let mut value = signed_list("v1.3.1", "GE-Proton11-19", 1);
    value["builds"] = json!([{
        "id": "fast",
        "name": "Fast",
        "line": "A build of the test's own.",
        "repository": "https://forge.example/maker/fast",
        "executable": "bin/run.exe",
        "systems": [SYSTEM_NAME],
        "direct3d": "620",
    }]);
    value["direct3d"] = json!({
        "version": "620",
        "files": [entry_file("d3d12.zip", "zip", 80)],
    });
    let updates = updates_for(&scratch.path().join("updates"), &value);
    let build = updates.with_lists(|lists| lists.current().builds[0].clone());
    let mut settings = Settings::default();
    settings.build = Some("fast".to_owned());
    settings
        .warned_sources
        .insert("fast".to_owned(), builds::Source::of(&build));
    install_build(&data, &build, "v1", &[("bin/run.exe", 90)]);
    version(
        &data,
        "direct3d",
        "620",
        &[
            ("build/native/bin/x64/D3D12Core.dll", 40),
            ("LICENSE.txt", 4),
        ],
    );
    let context = context(Some(&updates), &settings);
    let before = part_bytes(&measure_quiet(&data, &context), Part::GameData);
    let cleared =
        storage::clear(&data_folder, Clearable::DownloadedUpdates, &context).expect("the clear");
    assert_eq!(cleared.freed, 0, "{:?}", cleared.stayed);
    assert!(
        data.join("tools/direct3d/620/files/build/native/bin/x64/D3D12Core.dll")
            .is_file()
    );
    assert_eq!(
        part_bytes(&measure_quiet(&data, &context), Part::GameData),
        before
    );
}
