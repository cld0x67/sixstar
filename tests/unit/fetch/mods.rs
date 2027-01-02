use std::env;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use aws_lc_rs::digest;
#[cfg(target_os = "linux")]
use rustix::fs::RenameFlags;
#[cfg(target_os = "linux")]
use rustix::io::Errno;
use tar::EntryType;

#[cfg(target_os = "linux")]
use super::archives::link;
use super::archives::{file, folder, second_name, tar, tar_gz, zip};
use super::server::{self, Server};
use super::{Cancel, FetchError, Scratch, fs, quick};
use crate::engine::builds;
use crate::engine::list::{self, Kind, Mod, ModFile};
#[cfg(windows)]
use crate::engine::mods::fault;
#[cfg(target_os = "linux")]
use crate::engine::mods::publish::fault;
use crate::engine::mods::{self, Error, Store};
use crate::engine::setup::{self, SetupError};
use crate::engine::state::{DataFolder, Folders, State};

#[cfg(target_os = "linux")]
const STORE: &str = "tools/.mods";
#[cfg(windows)]
const STORE: &str = "tools/.mods-windows";
#[cfg(target_os = "linux")]
const INDEX: &str = "tools/.mods/current/installed.json";
#[cfg(windows)]
const INDEX: &str = "tools/.mods-windows/installed.json";
/// The folder the game loads the mods that are on from inside the data folder.
#[cfg(target_os = "linux")]
const GAME_MODS: &str = "game/mods";
#[cfg(windows)]
const GAME_MODS: &str = "game/mods-windows";
/// Where the changed files of a mod wait for it.
#[cfg(target_os = "linux")]
const GAME_KEPT: &str = "game/mods-kept";
#[cfg(windows)]
const GAME_KEPT: &str = "game/mods-windows-kept";
/// Where a code file the game or a person wrote is set aside.
#[cfg(target_os = "linux")]
const GAME_ASIDE: &str = "game/mods-set-aside";
#[cfg(windows)]
const GAME_ASIDE: &str = "game/mods-windows-set-aside";

/// Where a kill cuts an install or an update: between the two downloads and at each durable step.
/// A number behind a step is how often it is reached.
#[cfg(target_os = "linux")]
const INSTALL_CUTS: &[&str] = &["between", "write", "sync", "rename", "published"];
#[cfg(windows)]
const INSTALL_CUTS: &[&str] = &[
    "founded", "empty", "listed 1", "made 1", "listed 2", "made 2", "between", "packed 1",
    "packed 2", "written", "renamed",
];
/// The cuts of an install in a store that is there already.
#[cfg(target_os = "linux")]
const UPDATE_CUTS: &[&str] = INSTALL_CUTS;
#[cfg(windows)]
const UPDATE_CUTS: &[&str] = &[
    "listed 1", "made 1", "listed 2", "made 2", "between", "packed 1", "packed 2", "written",
    "renamed",
];
/// While the replaced packages are deleted.
#[cfg(target_os = "linux")]
const CLEANUP_CUTS: &[&str] = &["cleanup", "removed"];
#[cfg(windows)]
const CLEANUP_CUTS: &[&str] = &["cleanup 1", "removed 1", "cleanup 2", "removed 2"];
/// The cuts of a removal, with whether the drive cannot exchange two folders.
#[cfg(target_os = "linux")]
const REMOVAL_CUTS: &[(&[&str], bool)] = &[
    (
        &[
            "write",
            "sync",
            "rename",
            "published",
            "noted",
            "cleanup",
            "removed",
        ],
        false,
    ),
    (
        &["pending", "detached", "reserved", "linked", "committed"],
        true,
    ),
];
#[cfg(windows)]
const REMOVAL_CUTS: &[(&[&str], bool)] = &[(&["written", "renamed", "cleanup", "removed"], false)];

/// Whether the change is through at this one of the [`UPDATE_CUTS`].
fn is_through(cut: &str) -> bool {
    matches!(cut, "published" | "renamed")
}

fn data(root: &Scratch) -> DataFolder {
    open_data(root)
}

fn open_data(root: &Path) -> DataFolder {
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("data"),
    })
    .unwrap();
    state.settings_mut().game_folder = Some(root.join("originals"));
    state.settings_mut().game_exe = Some(root.join("originals/start.exe"));
    state.judge().unwrap()
}

fn package(server: &Server, bytes: &[u8], kind: Kind, names: &[&str]) -> Mod {
    Mod {
        id: "light".to_owned(),
        name: "Light".to_owned(),
        line: "Light kit".to_owned(),
        credits: "Samples".to_owned(),
        licence: "MIT".to_owned(),
        group: None,
        maker: None,
        tested: false,
        needs: vec![],
        files: vec![ModFile {
            file: list::File {
                addresses: vec![server.address("release")],
                kind,
                size: bytes.len() as u64,
                sha256: digest::digest(&digest::SHA256, bytes)
                    .as_ref()
                    .try_into()
                    .unwrap(),
            },
            installed: names.iter().map(|name| (*name).to_owned()).collect(),
            within: None,
        }],
    }
}

fn install(data: &DataFolder, server: &Server, entry: &Mod) -> Result<Store, Error> {
    mods::install_with(
        &quick(server.door),
        data,
        entry,
        &[],
        &Cancel::default(),
        &mut |_| {},
    )
}

fn install_helpers(
    data: &DataFolder,
    server: &Server,
    entry: &Mod,
    helpers: &[list::Helper],
) -> Result<Store, Error> {
    mods::install_with(
        &quick(server.door),
        data,
        entry,
        helpers,
        &Cancel::default(),
        &mut |_| {},
    )
}

const A_NAME: &str = "Alpha.asi";
const B_NAME: &str = "Beta.asi";
const H_NAME: &str = "ViceHook.dll";
const H_ID: &str = "hook";
const H_DISPLAY: &str = "ViceHook";
const A_ONE: &[u8] = b"alpha first";
const A_TWO: &[u8] = b"alpha second";
const B_ONE: &[u8] = b"beta first";
const H_ONE: &[u8] = b"hook first";
const H_TWO: &[u8] = b"hook second";

fn address(door: std::net::SocketAddr, path: &str) -> String {
    format!("http://{door}/{}", path.trim_start_matches('/'))
}

fn file_at(address: String, bytes: &[u8], installed: &[&str]) -> ModFile {
    ModFile {
        file: list::File {
            addresses: vec![address],
            kind: Kind::Plain,
            size: bytes.len() as u64,
            sha256: digest::digest(&digest::SHA256, bytes)
                .as_ref()
                .try_into()
                .unwrap(),
        },
        installed: installed.iter().map(|name| (*name).to_owned()).collect(),
        within: None,
    }
}

fn mod_entry(id: &str, name: &str, needs: &[&str], files: Vec<ModFile>) -> Mod {
    Mod {
        id: id.to_owned(),
        name: name.to_owned(),
        line: "A line".to_owned(),
        credits: "Samples".to_owned(),
        licence: "MIT".to_owned(),
        group: None,
        maker: None,
        tested: false,
        needs: needs.iter().map(|id| (*id).to_owned()).collect(),
        files,
    }
}

fn helper_def(id: &str, name: &str, files: Vec<ModFile>) -> list::Helper {
    list::Helper {
        id: id.to_owned(),
        name: name.to_owned(),
        licence: "MIT".to_owned(),
        credits: "Samples".to_owned(),
        files,
    }
}

fn alpha(door: std::net::SocketAddr, bytes: &[u8], path: &str) -> Mod {
    mod_entry(
        "alpha",
        "Alpha",
        &[H_ID],
        vec![file_at(address(door, path), bytes, &[A_NAME])],
    )
}

fn beta(door: std::net::SocketAddr, bytes: &[u8], path: &str) -> Mod {
    mod_entry(
        "beta",
        "Beta",
        &[H_ID],
        vec![file_at(address(door, path), bytes, &[B_NAME])],
    )
}

fn hook(door: std::net::SocketAddr, bytes: &[u8], path: &str) -> list::Helper {
    helper_def(
        H_ID,
        H_DISPLAY,
        vec![file_at(address(door, path), bytes, &[H_NAME])],
    )
}

fn answer(path: &str, stream: &mut std::net::TcpStream) -> std::io::Result<()> {
    let body: &[u8] = match path {
        "/a-one" => A_ONE,
        "/a-two" => A_TWO,
        "/b-one" => B_ONE,
        "/h-one" => H_ONE,
        "/h-two" => H_TWO,
        _ => return server::head(stream, "404 Not Found", "Content-Length: 0\r\n"),
    };
    server::send_whole(stream, body)
}

fn world() -> Server {
    Server::start(|_, request, stream| answer(&request.path, stream))
}

fn gated() -> (Server, Arc<AtomicBool>) {
    let bad = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&bad);
    let server = Server::start(move |_, request, stream| {
        if flag.load(Ordering::Acquire) && request.path == "/h-two" {
            return server::head(stream, "500 Internal Server Error", "Content-Length: 0\r\n");
        }
        answer(&request.path, stream)
    });
    (server, bad)
}

fn dead_world() -> Server {
    Server::of(b"")
}

fn view_files(data: &DataFolder) -> Vec<(String, Vec<u8>)> {
    view(data).unwrap()
}

/// What the store gives the game to load, or why a start is refused.
#[cfg(target_os = "linux")]
fn view(data: &DataFolder) -> Result<Vec<(String, Vec<u8>)>, Error> {
    Ok(match mods::active(&mods::Tools::find(data.path())?)? {
        Some(folder) => view_files_at(&folder),
        None => Vec::new(),
    })
}

#[cfg(windows)]
fn view(data: &DataFolder) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let is_on = mods::active(&mods::Tools::find(data.path())?)?;
    let store = Store::read(data.path())?;
    let files: Vec<_> = mods::loaded(&store)
        .into_iter()
        .map(|(name, slot)| {
            let file = data.path().join(STORE).join(slot).join(name);
            (name.to_owned(), fs::read(file).unwrap())
        })
        .collect();
    assert_eq!(is_on, !files.is_empty());
    Ok(files)
}

/// The files below `folder` by their path in it, as the game finds them.
fn view_files_at(folder: &Path) -> Vec<(String, Vec<u8>)> {
    fn visit(folder: &Path, prefix: &str, files: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let key = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let path = entry.path();
            if fs::metadata(&path).unwrap().is_dir() {
                visit(&path, &key, files);
            } else {
                files.push((key, fs::read(&path).unwrap()));
            }
        }
    }
    let mut files = Vec::new();
    visit(folder, "", &mut files);
    files.sort();
    files
}

fn pairs(expected: &[(&str, &[u8])]) -> Vec<(String, Vec<u8>)> {
    expected
        .iter()
        .map(|(name, bytes)| ((*name).to_owned(), (*bytes).to_vec()))
        .collect()
}

/// The raw index text, and the helper records it holds.
fn index_value(data: &DataFolder) -> Option<serde_json::Value> {
    let text = fs::read_to_string(data.path().join(INDEX)).ok()?;
    Some(serde_json::from_str(&text).unwrap())
}

fn helper_records(data: &DataFolder) -> usize {
    let Some(value) = index_value(data) else {
        return 0;
    };
    let Some(helpers) = value.get("helpers").and_then(serde_json::Value::as_array) else {
        return 0;
    };
    helpers.len()
}

fn helper_file(data: &DataFolder, name: &str) -> PathBuf {
    let value = index_value(data).expect("an index");
    let slot = value["helpers"][0]["slot"].as_str().expect("a helper slot");
    data.path().join(STORE).join(slot).join(name)
}

/// The start folder of a build prepared from the real preparation path, with the files of its
/// `mods` folder as the game would load them.
#[cfg(target_os = "linux")]
fn prepared(data: &DataFolder, root: &Path) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let sdl = root.join("controller");
    if !sdl.join("SDL3.dll").is_file() {
        fs::create_dir_all(&sdl).unwrap();
        fs::write(sdl.join("SDL3.dll"), b"controller").unwrap();
    }
    let release = root.join("release/files");
    if !release.join("game.exe").is_file() {
        fs::create_dir_all(&release).unwrap();
        fs::write(release.join("game.exe"), b"MZ").unwrap();
    }
    let build = builds::Installed {
        source: [1; 32].into(),
        sha256: [0; 32].into(),
        id: "test".to_owned(),
        version: "v1".to_owned(),
        published: 1,
        fraction: String::new(),
        root: release,
        executable: "game.exe".into(),
        damaged: false,
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: crate::engine::list::Engine::Larp,
    };
    let exe = setup::prepare_build(data, &build, &sdl).map_err(|error| match error {
        SetupError::Mods(error) => error,
        other => panic!("{other:?}"),
    })?;
    let folder = exe.with_file_name("mods");
    match fs::read_dir(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(Error::File(error)),
        Ok(_) => Ok(view_files_at(&folder)),
    }
}

/// The server that gives `SDL3.dll` for the starts of [`prepared`] on Windows, made once.
#[cfg(windows)]
fn sdl3_server() -> &'static Server {
    static SERVER: std::sync::OnceLock<Server> = std::sync::OnceLock::new();
    SERVER.get_or_init(|| Server::of(b"sdl"))
}

/// The `SDL3.dll` package the start of a build asks for on Windows, made once.
#[cfg(windows)]
fn sdl3_package() -> crate::engine::fetch::Package {
    let file = b"sdl";
    crate::engine::fetch::Package {
        name: "sdl3-windows".to_owned(),
        version: "3".to_owned(),
        addresses: vec![sdl3_server().address("sdl")],
        size: file.len() as u64,
        sha256: super::sha256(file),
        kind: crate::engine::fetch::Kind::File {
            name: "SDL3.dll".to_owned(),
        },
        unpacked_size: 0,
    }
}

/// The start folder of a build prepared from the real preparation path, with the files the game
/// finds behind the junction of its `mods` folder.
#[cfg(windows)]
fn prepared(data: &DataFolder, root: &Path) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let release = root.join("release/files");
    if !release.join("game.exe").is_file() {
        fs::create_dir_all(&release).unwrap();
        fs::write(release.join("game.exe"), b"MZ").unwrap();
    }
    let build = builds::Installed {
        source: [1; 32].into(),
        sha256: [0; 32].into(),
        id: "test".to_owned(),
        version: "v1".to_owned(),
        published: 1,
        fraction: String::new(),
        root: release,
        executable: "game.exe".into(),
        damaged: false,
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: crate::engine::list::Engine::Larp,
    };
    let files = setup::Files {
        larp: None,
        build: Some(build),
        maker: Some(list::CardMaker::Nvidia),
        sdl3: sdl3_package(),
        direct3d: None,
    };
    let ready = setup::prepare_with(
        &quick(sdl3_server().door),
        data.path(),
        &files,
        &Cancel::default(),
        &mut |_| {},
    )
    .map_err(|error| match error {
        SetupError::Mods(error) => error,
        other => panic!("{other:?}"),
    })?;
    let folder = ready.larp.join("mods");
    match fs::read_dir(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(Error::File(error)),
        Ok(_) => Ok(view_files_at(&folder)),
    }
}

/// After a change that follows a cut, the store holds a package with its list for each record and
/// nothing else. On Linux a cut may leave a folder that nobody uses.
#[cfg(target_os = "linux")]
fn assert_tidy(_data: &DataFolder, _cut: &str) {}

#[cfg(windows)]
fn assert_tidy(data: &DataFolder, cut: &str) {
    let index = index_value(data).expect("an index");
    let mut expected = vec!["installed.json".to_owned()];
    for part in ["installed", "helpers"] {
        for record in index[part].as_array().expect("records") {
            let slot = record["slot"].as_str().expect("a slot");
            expected.extend([slot.to_owned(), format!("{slot}.json")]);
        }
    }
    expected.sort();
    // The record of the game folder is a start's, which writes it beside the store's own.
    let mut found = store_names(data);
    found.retain(|name| name != "game-mods.json");
    assert_eq!(found, expected, "{cut}");
}

/// The entries of the store's folder.
fn store_names(data: &DataFolder) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(data.path().join(STORE))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// What is left in a store of no mods, but the records Windows makes first.
fn leftovers(data: &DataFolder) -> Vec<String> {
    let mut names = store_names(data);
    names.retain(|name| cfg!(target_os = "linux") || name != "installed.json");
    names
}

fn interrupted(root: &Path, door: std::net::SocketAddr, action: &str, point: &str, deny: bool) {
    let status = Command::new(env::current_exe().unwrap())
        .args([
            "engine::fetch::tests::mods::interrupted_mod_change",
            "--exact",
            "--ignored",
        ])
        .env("MOD_ROOT", root)
        .env("MOD_DOOR", door.to_string())
        .env("MOD_ACTION", action)
        .env("MOD_POINT", point)
        .env("MOD_FLAGS", if deny { "deny" } else { "open" })
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73), "{action} at {point}, deny={deny}");
}

fn first_len(action: &str) -> u64 {
    match action {
        "install" => A_ONE.len() as u64,
        "update" => A_TWO.len() as u64,
        _ => panic!("no download for {action}"),
    }
}

#[test]
#[ignore = "started by the interrupted mod tests"]
fn interrupted_mod_change() {
    let root = PathBuf::from(env::var_os("MOD_ROOT").unwrap());
    let door: std::net::SocketAddr = env::var("MOD_DOOR").unwrap().parse().unwrap();
    let action = env::var("MOD_ACTION").unwrap();
    let point = env::var("MOD_POINT").unwrap();
    #[cfg(target_os = "linux")]
    {
        if env::var("MOD_FLAGS").unwrap() == "deny" {
            fault::deny(
                RenameFlags::NOREPLACE.union(RenameFlags::EXCHANGE),
                Errno::INVAL,
            );
        }
        fault::stop_at(point.clone());
    }
    #[cfg(windows)]
    {
        let (step, time) = point.split_once(' ').unwrap_or((&point, "1"));
        fault::stop_at(step.to_owned(), time.parse().unwrap());
    }
    let data = open_data(&root);
    let hooks_one = [hook(door, H_ONE, "/h-one")];
    let hooks_two = [hook(door, H_TWO, "/h-two")];
    match action.as_str() {
        "install" => {
            let first = first_len("install");
            let mut reached = 0;
            let result = mods::install_with(
                &quick(door),
                &data,
                &alpha(door, A_ONE, "/a-one"),
                &hooks_one,
                &Cancel::default(),
                &mut |progress| {
                    if progress.step == super::Step::Downloading
                        && progress.total > first
                        && progress.done == first
                    {
                        reached += 1;
                        if point == "between" && reached == 2 {
                            #[expect(
                                clippy::exit,
                                reason = "the child must not run cleanup destructors"
                            )]
                            process::exit(73);
                        }
                    }
                },
            );
            result.unwrap();
        }
        "update" => {
            let first = first_len("update");
            let mut reached = 0;
            let result = mods::install_with(
                &quick(door),
                &data,
                &alpha(door, A_TWO, "/a-two"),
                &hooks_two,
                &Cancel::default(),
                &mut |progress| {
                    if progress.step == super::Step::Downloading
                        && progress.total > first
                        && progress.done == first
                    {
                        reached += 1;
                        if point == "between" && reached == 2 {
                            #[expect(
                                clippy::exit,
                                reason = "the child must not run cleanup destructors"
                            )]
                            process::exit(73);
                        }
                    }
                },
            );
            result.unwrap();
        }
        "remove" => {
            let store = Store::read(data.path()).unwrap();
            let [item] = store.installed() else {
                panic!("one mod to remove");
            };
            mods::remove(&data, item).unwrap();
        }
        _ => panic!("unknown action {action}"),
    }
    panic!("the point {point} was not reached");
}

#[test]
fn each_download_is_pinned_and_only_the_named_members_are_published() {
    let root = Scratch::new("mod-members");
    let data = data(&root);
    let members = [
        ("light.dll", file(b"library", 0o644)),
        ("prefs", folder()),
        ("prefs/default.ini", file(b"setting", 0o644)),
        ("other.asi", file(b"not installed", 0o644)),
    ];
    for (kind, archive) in [
        (Kind::Zip, zip(&members)),
        (Kind::Tar, tar(&members)),
        (Kind::TarGz, tar_gz(&members)),
    ] {
        let bytes = archive.clone();
        let server = Server::start(move |_, request, stream| match request.path.as_str() {
            "/gone" => server::head(stream, "404 Not Found", "Content-Length: 0\r\n"),
            "/other" => server::send_whole(stream, b"one"),
            _ => server::send_whole(stream, &bytes),
        });
        let mut entry = package(&server, &archive, kind, &["light.dll", "prefs/default.ini"]);
        entry.files[0]
            .file
            .addresses
            .insert(0, server.address("gone"));
        let mut extra = package(&server, b"one", Kind::Plain, &["other.dll"]);
        extra.files[0].file.addresses = vec![server.address("other")];
        entry.files.extend(extra.files);
        let store = install(&data, &server, &entry).unwrap();
        assert!(matches!(
            install(&data, &server, &entry),
            Err(Error::Installed)
        ));
        assert_eq!(
            server
                .requests()
                .into_iter()
                .map(|request| request.path)
                .collect::<Vec<_>>(),
            ["/gone", "/release", "/other"]
        );
        let [item] = store.installed() else {
            panic!("expected one installation")
        };
        assert!(item.enabled());
        assert!(!item.is_local());
        let package = item.folder(&data);
        assert_eq!(fs::read(package.join("light.dll")).unwrap(), b"library");
        assert_eq!(
            fs::read(package.join("prefs/default.ini")).unwrap(),
            b"setting"
        );
        assert_eq!(fs::read(package.join("other.dll")).unwrap(), b"one");
        assert!(!package.join("other.asi").try_exists().unwrap());
        let off = mods::set_enabled(&data, item, false).unwrap();
        assert_eq!(fs::read(package.join("light.dll")).unwrap(), b"library");
        let back = mods::set_enabled(&data, &off.installed()[0], true).unwrap();
        assert_eq!(back, store);
        assert_eq!(server.starts(), [0, 0, 0]);
        mods::remove(&data, item).unwrap();
        assert!(!package.try_exists().unwrap());
    }
}

#[test]
fn pinned_downloads_stay_pinned_after_local_import() {
    let root = Scratch::new("mod-pins");
    let data = data(&root);
    let local = root.join("light");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("mine.dll"), b"mine").unwrap();
    let before = mods::inspect(&local)
        .unwrap()
        .import(&data, &Cancel::default())
        .unwrap();
    let server = Server::of(b"actual");
    let wrong = package(&server, b"pinned", Kind::Plain, &["kit.asi"]);
    assert!(matches!(
        install(&data, &server, &wrong),
        Err(Error::Download(FetchError::WrongSha256 { .. }))
    ));
    let short = package(&server, b"short", Kind::Plain, &["kit.asi"]);
    assert!(matches!(
        install(&data, &server, &short),
        Err(Error::Download(FetchError::WrongSize { .. }))
    ));
    assert_eq!(Store::read(data.path()).unwrap(), before);
    assert_eq!(
        fs::read(before.installed()[0].folder(&data).join("mine.dll")).unwrap(),
        b"mine"
    );
}

#[test]
fn a_replacement_after_verification_cannot_supply_a_plain_file_or_an_archive() {
    let root = Scratch::new("mod-replacement");
    let data = data(&root);
    for (kind, good, other) in [
        (Kind::Plain, b"one".to_vec(), b"two".to_vec()),
        (
            Kind::Tar,
            tar(&[("kit.asi", file(b"one", 0o644))]),
            tar(&[("kit.asi", file(b"two", 0o644))]),
        ),
    ] {
        let server = Server::of(&good);
        let entry = package(&server, &good, kind, &["kit.asi"]);
        let path = data
            .path()
            .join(format!("{STORE}/.{}.work/download", super::sha256(&good)));
        let mut changed = false;
        let result = mods::install_with(
            &quick(server.door),
            &data,
            &entry,
            &[],
            &Cancel::default(),
            &mut |progress| {
                if progress.step == super::Step::Checking
                    && progress.done == progress.total
                    && !changed
                {
                    fs::rename(&path, root.join("verified")).unwrap();
                    fs::write(&path, &other).unwrap();
                    changed = true;
                }
            },
        );
        assert!(changed);
        assert!(matches!(result, Err(Error::Changed)), "{result:?}");
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
        assert_eq!(fs::read(root.join("verified")).unwrap(), good);
    }
}

/// Windows moves no folder in which this process holds a file open.
#[cfg(target_os = "linux")]
#[test]
fn replacing_the_store_during_a_download_never_redirects_publication_or_cleanup() {
    let root = Scratch::new("mod-store-move");
    let data = data(&root);
    let server = Server::of(b"first");
    let entry = package(&server, b"first", Kind::Plain, &["kit.asi"]);
    let store = data.path().join("tools/.mods");
    let moved = root.join("moved");
    let mut replacement = None;
    let result = mods::install_with(
        &quick(server.door),
        &data,
        &entry,
        &[],
        &Cancel::default(),
        &mut |progress| {
            if progress.step == super::Step::Checking
                && progress.done == progress.total
                && replacement.is_none()
            {
                fs::rename(&store, &moved).unwrap();
                let slot = fs::read_dir(&moved)
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name())
                    .find(|name| name.to_str().unwrap().starts_with("pkg-"))
                    .unwrap();
                let folder = store.join(slot);
                fs::create_dir_all(&folder).unwrap();
                fs::write(folder.join("keep"), b"not a mod").unwrap();
                replacement = Some(folder);
            }
        },
    );
    result.unwrap_err();
    assert_eq!(
        fs::read(replacement.unwrap().join("keep")).unwrap(),
        b"not a mod"
    );
    assert!(!store.join("current").try_exists().unwrap());
    assert!(!moved.join("current").try_exists().unwrap());
}

#[cfg(target_os = "linux")]
#[test]
fn a_tools_folder_that_changes_during_a_download_gets_no_mod() {
    for (replaced, chained) in [(false, false), (true, false), (false, true), (true, true)] {
        let root = Scratch::new("mod-tools-move");
        let data = data(&root);
        let place = root.canonicalize().unwrap();
        let [first, second, aside] = ["first", "second", "aside"].map(|name| place.join(name));
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(second.join(".mods")).unwrap();
        fs::write(second.join(".mods/keep"), b"not a mod").unwrap();
        let link = data.path().join("tools");
        let hop = place.join("hop");
        if chained {
            std::os::unix::fs::symlink(&hop, &link).unwrap();
            std::os::unix::fs::symlink(&first, &hop).unwrap();
        } else {
            std::os::unix::fs::symlink(&first, &link).unwrap();
        }
        let server = Server::of(b"first");
        let entry = package(&server, b"first", Kind::Plain, &["kit.asi"]);
        let mut moved = false;
        let result = mods::install_with(
            &quick(server.door),
            &data,
            &entry,
            &[],
            &Cancel::default(),
            &mut |progress| {
                if progress.step == super::Step::Checking
                    && progress.done == progress.total
                    && !moved
                {
                    if replaced {
                        fs::rename(&first, &aside).unwrap();
                        fs::rename(&second, &first).unwrap();
                    } else if chained {
                        fs::remove_file(&hop).unwrap();
                        std::os::unix::fs::symlink(&second, &hop).unwrap();
                    } else {
                        fs::remove_file(&link).unwrap();
                        std::os::unix::fs::symlink(&second, &link).unwrap();
                    }
                    moved = true;
                }
            },
        );
        assert!(moved);
        result.unwrap_err();
        let (checked, other) = if replaced {
            (&aside, &first)
        } else {
            (&first, &second)
        };
        assert_eq!(fs::read(other.join(".mods/keep")).unwrap(), b"not a mod");
        assert_eq!(fs::read_dir(other.join(".mods")).unwrap().count(), 1);
        assert!(!checked.join(".mods/current").try_exists().unwrap());
        fs::remove_dir_all(other).unwrap();
        fs::rename(checked, other).unwrap();
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
        let store = install(&data, &server, &entry).unwrap();
        assert_eq!(
            fs::read(store.installed()[0].folder(&data).join("kit.asi")).unwrap(),
            b"first"
        );
    }
}

/// A listed mod is the bytes its list pinned: an edit of the person's stops every start until the
/// mod is off or gone, and neither of these ways out is refused.
#[test]
fn an_edited_listed_mod_never_loads_and_can_be_switched_off_removed_and_installed_again() {
    let root = Scratch::new("mod-edited");
    let data = data(&root);
    let server = Server::of(b"pinned");
    let entry = package(&server, b"pinned", Kind::Plain, &["kit.asi"]);
    let local = root.join("other.dll");
    fs::write(&local, b"other").unwrap();
    let view = || view(&data);
    let import = || {
        mods::inspect(&local)
            .unwrap()
            .import(&data, &Cancel::default())
    };
    let edited = |name: &str| name == "Light";
    for bytes in [b"edited".as_slice(), b"", b"pinned and more"] {
        let on = install(&data, &server, &entry).unwrap();
        let item = &on.installed()[0];
        let file = item.folder(&data).join("kit.asi");
        fs::write(&file, bytes).unwrap();
        assert!(matches!(view(), Err(Error::Edited(name)) if edited(&name)));
        assert!(matches!(import(), Err(Error::Edited(name)) if edited(&name)));
        assert_eq!(Store::read(data.path()).unwrap(), on);
        let off = mods::set_enabled(&data, item, false).unwrap();
        assert_eq!(view().unwrap(), []);
        let item = &off.installed()[0];
        assert!(matches!(
            mods::set_enabled(&data, item, true),
            Err(Error::Edited(name)) if edited(&name)
        ));
        assert_eq!(fs::read(&file).unwrap(), bytes);
        assert_eq!(mods::remove(&data, item).unwrap(), Store::default());
        assert!(!file.try_exists().unwrap());
        let again = install(&data, &server, &entry).unwrap();
        assert_eq!(view().unwrap(), pairs(&[("kit.asi", b"pinned")]));
        let file = again.installed()[0].folder(&data).join("kit.asi");
        fs::write(&file, bytes).unwrap();
        // Removed while it is on.
        assert_eq!(
            mods::remove(&data, &again.installed()[0]).unwrap(),
            Store::default()
        );
        assert_eq!(view().unwrap(), []);
    }
    let on = install(&data, &server, &entry).unwrap();
    let extra = on.installed()[0].folder(&data).join("notes.txt");
    fs::write(&extra, b"mine").unwrap();
    assert!(matches!(view(), Err(Error::Stray(path)) if path == extra));
    fs::rename(&extra, root.join("notes.txt")).unwrap();
    assert_eq!(view().unwrap(), pairs(&[("kit.asi", b"pinned")]));
}

/// Each of two changed mods must not be what keeps the other one on.
#[test]
fn two_edited_listed_mods_can_both_be_switched_off() {
    let root = Scratch::new("mods-edited");
    let data = data(&root);
    let server = Server::of(b"pinned");
    let mut entry = package(&server, b"pinned", Kind::Plain, &["kit.asi"]);
    install(&data, &server, &entry).unwrap();
    entry.id = "second".to_owned();
    entry.files[0].installed = vec!["set.asi".to_owned()];
    let mut store = install(&data, &server, &entry).unwrap();
    for (item, name) in store.installed().iter().zip(["kit.asi", "set.asi"]) {
        fs::write(item.folder(&data).join(name), b"edited").unwrap();
    }
    for index in [0, 1] {
        let item = store.installed()[index].clone();
        store = mods::set_enabled(&data, &item, false).unwrap();
    }
    assert!(store.installed().iter().all(|item| !item.enabled()));
    assert_eq!(view_files(&data), []);
}

/// Windows lets nobody replace the lock while it is held.
#[cfg(target_os = "linux")]
#[test]
fn a_replaced_game_lock_stops_publication() {
    let root = Scratch::new("mod-lock-move");
    let data = data(&root);
    let server = Server::of(b"first");
    let entry = package(&server, b"first", Kind::Plain, &["kit.asi"]);
    let lock = data.path().join("game.lock");
    let mut held = None;
    let result = mods::install_with(
        &quick(server.door),
        &data,
        &entry,
        &[],
        &Cancel::default(),
        &mut |progress| {
            if progress.step == super::Step::Checking && held.is_none() {
                fs::rename(&lock, root.join("old-lock")).unwrap();
                let file = fs::File::create_new(&lock).unwrap();
                file.try_lock().unwrap();
                held = Some(file);
            }
        },
    );
    assert!(held.is_some());
    assert!(matches!(result, Err(Error::GameState(_))));
    assert_eq!(Store::read(data.path()).unwrap(), Store::default());
}

#[test]
fn a_new_attempt_resumes_from_the_last_byte_of_the_cut_attempt() {
    let root = Scratch::new("mod-cut");
    let data = data(&root);
    let cut = Arc::new(AtomicBool::new(true));
    let cutting = Arc::clone(&cut);
    let file = b"0123456789abcdefghij";
    let server = Server::start(move |_, request, stream| {
        server::send_file(
            stream,
            request,
            file,
            "\"v1\"",
            cutting.load(Ordering::Acquire).then_some(2),
        )
    });
    let entry = package(&server, file, Kind::Plain, &["kit.asi"]);
    assert!(matches!(
        install(&data, &server, &entry),
        Err(Error::Download(FetchError::Cut { received: 6, .. }))
    ));
    assert_eq!(Store::read(data.path()).unwrap(), Store::default());
    let before = server.requests().len();
    cut.store(false, Ordering::Release);
    let store = install(&data, &server, &entry).unwrap();
    assert_eq!(&server.starts()[before..], &[6]);
    assert_eq!(
        fs::read(store.installed()[0].folder(&data).join("kit.asi")).unwrap(),
        file
    );
}

#[test]
fn pax_and_long_members_install_exactly() {
    let root = Scratch::new("mod-pax-long");
    let data = data(&root);
    let long = format!("{}/inside.dll", "a".repeat(110));
    let mut archive = tar::Builder::new(Vec::new());
    let mut pax = tar::Header::new_ustar();
    pax.set_entry_type(EntryType::XGlobalHeader);
    pax.set_mode(0o644);
    pax.set_size(0);
    let fields = pax.as_ustar_mut().expect("a ustar header");
    fields.name[..17].copy_from_slice(b"pax_global_header");
    pax.set_cksum();
    archive
        .append(&pax, &b""[..])
        .expect("pack the global header");
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(EntryType::Regular);
    header.set_mode(0o644);
    header.set_size(5);
    archive
        .append_data(&mut header, "kit.dll", &b"short"[..])
        .expect("pack the short member");
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(EntryType::Regular);
    header.set_mode(0o644);
    header.set_size(9);
    archive
        .append_data(&mut header, long.as_str(), &b"insideval"[..])
        .expect("pack the long member");
    let archive = archive.into_inner().expect("end the archive");
    let server = Server::of(&archive);
    let names = ["kit.dll", long.as_str()];
    let entry = package(&server, &archive, Kind::Tar, &names);
    let store = install(&data, &server, &entry).unwrap();
    let [item] = store.installed() else {
        panic!("expected one installation")
    };
    let package = item.folder(&data);
    assert_eq!(fs::read(package.join("kit.dll")).unwrap(), b"short");
    assert_eq!(fs::read(package.join(&long)).unwrap(), b"insideval");
}

#[cfg(target_os = "linux")]
#[test]
fn plain_publication_needs_only_download_space_and_never_replaces_a_file() {
    use crate::engine::mods::publish::fault;
    use rustix::fs::RenameFlags;
    use rustix::io::Errno;

    let root = Scratch::new("plain-publication");
    let data = data(&root);
    let server = Server::of(b"exact");
    let entry = package(&server, b"exact", Kind::Plain, &["kit.dll"]);
    let limit = &super::super::download::SPACE;
    limit.set(Some(4));
    assert!(matches!(
        install(&data, &server, &entry),
        Err(Error::Download(FetchError::NoSpace { missing: 1, .. }))
    ));
    limit.set(Some(5));
    let archive = package(&server, b"exact", Kind::Tar, &["kit.dll"]);
    assert!(matches!(
        install(&data, &server, &archive),
        Err(Error::Download(FetchError::NoSpace { missing: 5, .. }))
    ));
    fault::deny(RenameFlags::NOREPLACE, Errno::INVAL);
    let installed = install(&data, &server, &entry).unwrap();
    assert_eq!(fault::hits(), RenameFlags::NOREPLACE);
    assert_eq!(fault::plain_hits(), 1);
    let item = &installed.installed()[0];
    assert_eq!(
        fs::read(item.folder(&data).join("kit.dll")).unwrap(),
        b"exact"
    );
    assert_eq!(
        fs::read(data.path().join("tools/.mods/current/active/kit.dll")).unwrap(),
        b"exact"
    );
    let off = mods::set_enabled(&data, item, false).unwrap();
    assert_eq!(
        mods::set_enabled(&data, &off.installed()[0], true).unwrap(),
        installed
    );
    assert_eq!(server.starts(), [0]);
    mods::remove(&data, item).unwrap();
    let dest = root.join("dest");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("kit.dll"), b"keep").unwrap();
    let change = super::super::mod_files_many(
        &quick(server.door),
        &data.path().join("tools/.mods"),
        &[(&entry.files, dest.as_path())],
        &Cancel::default(),
        &mut |_| {},
    );
    assert!(matches!(change, Err(Error::File(e)) if e.kind() == std::io::ErrorKind::AlreadyExists));
    assert_eq!(fault::plain_hits(), 1);
    assert_eq!(fs::read(dest.join("kit.dll")).unwrap(), b"keep");
    assert_eq!(Store::read(data.path()).unwrap(), Store::default());
}

#[test]
fn tar_extensions_are_bounded_before_the_member_and_its_overrides_count() {
    static TOO_LARGE: [u8; 65_537] = [b'a'; 65_537];
    let root = Scratch::new("mod-extensions");
    let data = data(&root);
    let body = file(b"good", 0o644);
    let header = |bytes: &'static [u8]| (EntryType::XHeader, 0o644, bytes, "");
    let local = tar_gz(&[("header", header(b"16 path=kit.dll\n")), ("short", body)]);
    let server = Server::of(&local);
    let entry = package(&server, &local, Kind::TarGz, &["kit.dll"]);
    let before = install(&data, &server, &entry).unwrap();
    let folder = before.installed()[0].folder(&data);
    assert_eq!(fs::read(folder.join("kit.dll")).unwrap(), b"good");
    assert!(!folder.join("short").try_exists().unwrap());
    for kind in [
        EntryType::XHeader,
        EntryType::XGlobalHeader,
        EntryType::GNULongName,
        EntryType::GNULongLink,
    ] {
        let archive = tar_gz(&[("header", (kind, 0o644, &TOO_LARGE, "")), ("kit.dll", body)]);
        let server = Server::of(&archive);
        let entry = package(&server, &archive, Kind::TarGz, &["kit.dll"]);
        assert!(matches!(install(&data, &server, &entry), Err(Error::Limit)));
        assert_eq!(Store::read(data.path()).unwrap(), before);
    }
    for extension in [
        header(b"17 path=../x.dll\n"),
        header(b"9 size=2\n"),
        header(b"bogus\n"),
        header(b"16 path=kit.dll\n16 path=kit.dll\n"),
        header(b"16 path=kit.dll\n\n"),
        (EntryType::GNULongLink, 0o644, b"alias", ""),
    ] {
        let archive = tar(&[("header", extension), ("kit.dll", body)]);
        let server = Server::of(&archive);
        let entry = package(&server, &archive, Kind::Tar, &["kit.dll"]);
        install(&data, &server, &entry).unwrap_err();
        assert_eq!(Store::read(data.path()).unwrap(), before);
    }
    let global = (EntryType::XGlobalHeader, 0o644, b"".as_slice(), "");
    let mut entries = vec![("global", global); 4096];
    entries.push(("kit.dll", body));
    let archive = tar_gz(&entries);
    let server = Server::of(&archive);
    let entry = package(&server, &archive, Kind::TarGz, &["kit.dll"]);
    assert!(matches!(install(&data, &server, &entry), Err(Error::Limit)));
    assert_eq!(Store::read(data.path()).unwrap(), before);
}

#[test]
fn missing_ambiguous_and_special_members_leave_no_partial_install() {
    let root = Scratch::new("mod-bad");
    let data = data(&root);
    let plain = file(b"content", 0o644);
    for (name, packed) in [
        ("absent", plain),
        #[cfg(target_os = "linux")]
        ("bad", link("kit.dll")),
        ("bad", second_name("kit.dll")),
        ("bad", (EntryType::Fifo, 0o600, b"".as_slice(), "")),
        ("kit.dll", plain),
        ("KIT.dll", plain),
        ("../outside", plain),
        ("/absolute", plain),
        ("COM1.dll", plain),
        ("a./file", plain),
        ("bad\u{202e}.txt", plain),
        ("deep/a/b/c/d/e/f/g/h/i/j/k/l/m/n/o/p", plain),
    ] {
        let archive = tar(&[("kit.dll", plain), (name, packed)]);
        let server = Server::of(&archive);
        let names = if name == "absent" {
            vec!["kit.dll", "missing"]
        } else {
            vec!["kit.dll"]
        };
        let entry = package(&server, &archive, Kind::Tar, &names);
        install(&data, &server, &entry).unwrap_err();
        assert_eq!(
            Store::read(data.path()).unwrap(),
            Store::default(),
            "{name:?}"
        );
    }
    for name in ["..\\outside", "C:\\outside", "Kit.dll", "bad "] {
        let archive = zip(&[("kit.dll", plain), (name, plain)]);
        let server = Server::of(&archive);
        let entry = package(&server, &archive, Kind::Zip, &["kit.dll"]);
        install(&data, &server, &entry).unwrap_err();
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
    }
}

#[test]
fn within_installs_the_bytes_from_below_its_folder() {
    let root = Scratch::new("mod-within");
    let data = data(&root);
    let members = [
        ("mods/a.asi", file(b"below-code", 0o644)),
        ("mods/a/x.txt", file(b"below-data", 0o644)),
        ("a.asi", file(b"top-code", 0o644)),
        ("readme.txt", file(b"notes", 0o644)),
    ];
    let backslashes = [
        ("mods\\a.asi", file(b"below-code", 0o644)),
        ("mods\\a\\x.txt", file(b"below-data", 0o644)),
        ("a.asi", file(b"top-code", 0o644)),
        ("readme.txt", file(b"notes", 0o644)),
    ];
    for (kind, archive) in [
        (Kind::Zip, zip(&members)),
        (Kind::Zip, zip(&backslashes)),
        (Kind::Tar, tar(&members)),
        (Kind::TarGz, tar_gz(&members)),
    ] {
        let server = Server::of(&archive);
        let mut entry = package(&server, &archive, kind, &["a.asi", "a/x.txt"]);
        entry.files[0].within = Some("mods/".to_owned());
        let store = install(&data, &server, &entry).unwrap();
        let [item] = store.installed() else {
            panic!("expected one installation")
        };
        let package = item.folder(&data);
        assert_eq!(fs::read(package.join("a.asi")).unwrap(), b"below-code");
        assert_eq!(fs::read(package.join("a/x.txt")).unwrap(), b"below-data");
        assert!(!package.join("mods").try_exists().unwrap());
        assert!(!package.join("readme.txt").try_exists().unwrap());
        mods::remove(&data, item).unwrap();
    }
}

#[test]
fn an_unsafe_or_missing_within_leaves_nothing_behind() {
    let root = Scratch::new("mod-within-bad");
    let data = data(&root);
    let archive = zip(&[
        ("mods/a.asi", file(b"code", 0o644)),
        ("readme.txt", file(b"notes", 0o644)),
    ]);
    let store_root = data.path().join(STORE);
    for within in ["../mods/", "/mods/", "mods"] {
        let server = Server::of(&archive);
        let mut entry = package(&server, &archive, Kind::Zip, &["a.asi"]);
        entry.files[0].within = Some(within.to_owned());
        assert!(matches!(
            install(&data, &server, &entry),
            Err(Error::Package)
        ));
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
        assert!(server.requests().is_empty(), "{within}");
        if store_root.try_exists().unwrap() {
            assert_eq!(leftovers(&data), [""; 0], "{within}");
        }
    }
    let server = Server::of(&archive);
    let mut entry = package(&server, &archive, Kind::Zip, &["a.asi"]);
    entry.files[0].within = Some("bin/".to_owned());
    assert!(matches!(
        install(&data, &server, &entry),
        Err(Error::Package)
    ));
    assert_eq!(Store::read(data.path()).unwrap(), Store::default());
    assert!(!server.requests().is_empty());
    assert_eq!(leftovers(&data), [""; 0]);
}

/// The package the launcher of `e13b12f` wrote for [`two_file_entry`], measured on its code
/// before the pin became a set.
const LEGACY_PIN: &str = "88cfd462e11701d17cf2056cb0f62a2ee17e0349549352c6440048e52fbc51a1";

fn two_file_server() -> Server {
    Server::start(|_, request, stream| match request.path.as_str() {
        "/first" => server::send_whole(stream, b"first"),
        _ => server::send_whole(stream, b"second"),
    })
}

fn two_file_entry(server: &Server, reversed: bool) -> Mod {
    let part = |path: &str, bytes: &[u8], name: &str| ModFile {
        file: list::File {
            addresses: vec![server.address(path)],
            kind: Kind::Plain,
            size: bytes.len() as u64,
            sha256: digest::digest(&digest::SHA256, bytes)
                .as_ref()
                .try_into()
                .unwrap(),
        },
        installed: vec![name.to_owned()],
        within: None,
    };
    let mut files = vec![
        part("first", b"first", "a.asi"),
        part("second", b"second", "b.dll"),
    ];
    if reversed {
        files.reverse();
    }
    Mod {
        id: "light".to_owned(),
        name: "Light".to_owned(),
        line: "Light kit".to_owned(),
        credits: "Samples".to_owned(),
        licence: "MIT".to_owned(),
        group: None,
        maker: None,
        tested: false,
        needs: vec![],
        files,
    }
}

#[test]
fn a_record_of_e13b12f_still_matches_an_entry_without_within() {
    let root = Scratch::new("legacy-pin");
    let data = data(&root);
    let server = two_file_server();
    let entry = two_file_entry(&server, false);
    let store = install(&data, &server, &entry).unwrap();
    assert_eq!(store.installed().len(), 1);
    assert!(store.installed()[0].matches(&entry));
    let index = data.path().join(INDEX);
    let text = fs::read_to_string(&index).unwrap();
    let start = text.find("\"package\":\"").expect("a package pin") + "\"package\":\"".len();
    let end = start + 64;
    let old = format!("{}{LEGACY_PIN}{}", &text[..start], &text[end..]);
    fs::write(&index, old).unwrap();
    let store = Store::read(data.path()).unwrap();
    assert!(store.installed()[0].matches(&entry));
    assert!(matches!(
        install(&data, &server, &entry),
        Err(Error::Installed)
    ));
}

#[test]
fn a_pin_ignores_the_order_of_files_and_installed_paths() {
    let root = Scratch::new("pin-order");
    let data = data(&root);
    let server = two_file_server();
    let entry = two_file_entry(&server, false);
    let store = install(&data, &server, &entry).unwrap();
    assert!(store.installed()[0].matches(&two_file_entry(&server, true)));

    let members = [
        ("x.asi", file(b"code", 0o644)),
        ("y.ini", file(b"data", 0o644)),
    ];
    let archive = tar(&members);
    let server = Server::of(&archive);
    let mut first = package(&server, &archive, Kind::Tar, &["x.asi", "y.ini"]);
    first.id = "other".to_owned();
    install(&data, &server, &first).unwrap();
    let mut reordered = first.clone();
    reordered.files[0].installed.reverse();
    let mut moved = first;
    moved.files[0].within = Some("sub/".to_owned());
    let store = Store::read(data.path()).unwrap();
    assert!(
        store
            .installed()
            .iter()
            .any(|item| item.matches(&reordered))
    );
    assert!(!store.installed().iter().any(|item| item.matches(&moved)));
}

/// Windows opens a release's folder under any spelling, so its own files count under any too.
#[test]
fn a_persons_file_beside_the_mods_of_a_release_is_named_and_the_releases_own_is_not() {
    let data = Scratch::new("added-mod");
    let shipped = if cfg!(windows) {
        "Mods/One.asi"
    } else {
        "mods/one.asi"
    };
    let archive = zip(&[(shipped, file(b"one", 0o644))]);
    let server = Server::of(&archive);
    let kind = super::Kind::Zip;
    let release = super::package("1.0", kind, &archive, &[server.address("release")]);
    let root = super::fetch_quick(&data, &release, server.door).unwrap();
    let added = || super::super::added(&root, [PathBuf::from("mods")]).unwrap();
    assert_eq!(added(), None);
    let own = root.join("mods").join("own.asi");
    fs::write(&own, b"own").unwrap();
    assert_eq!(added(), Some(own));
}

#[test]
fn a_mod_and_the_helper_it_needs_install_together_with_one_progress() {
    let root = Scratch::new("helper-install");
    let data = data(&root);
    let server = world();
    let a = alpha(server.door, A_ONE, "/a-one");
    let b = beta(server.door, B_ONE, "/b-one");
    let hooks = [hook(server.door, H_ONE, "/h-one")];
    let mut seen = Vec::new();
    let store = mods::install_with(
        &quick(server.door),
        &data,
        &a,
        &hooks,
        &Cancel::default(),
        &mut |progress| seen.push(progress),
    )
    .unwrap();
    assert_eq!(store.installed().len(), 1);
    assert!(store.installed()[0].enabled());
    assert_eq!(helper_records(&data), 1);
    let total = (A_ONE.len() + H_ONE.len()) as u64;
    assert!(
        seen.iter().all(|progress| progress.total == total),
        "{seen:?}"
    );
    let downloading: Vec<_> = seen
        .iter()
        .filter(|progress| progress.step == super::Step::Downloading)
        .collect();
    assert!(
        downloading
            .windows(2)
            .all(|pair| pair[0].done <= pair[1].done)
    );
    assert_eq!(downloading.first().unwrap().done, 0);
    assert_eq!(downloading.last().unwrap().done, total);
    let full = downloading
        .iter()
        .position(|progress| progress.done == total)
        .expect("a full bar");
    assert!(
        downloading[..full]
            .iter()
            .all(|progress| progress.done < total)
    );
    let boundary = downloading
        .iter()
        .position(|progress| progress.done == A_ONE.len() as u64)
        .expect("the first download's end");
    assert!(boundary < full);
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)])
    );
    let paths: Vec<_> = server.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, ["/a-one", "/h-one"]);
    let closed = dead_world();
    let hooks_closed = [hook(closed.door, H_ONE, "/h")];
    let store = mods::install_with(
        &quick(server.door),
        &data,
        &b,
        &hooks_closed,
        &Cancel::default(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(store.installed().len(), 2);
    assert!(store.installed().iter().all(mods::Installed::enabled));
    assert_eq!(helper_records(&data), 1);
    assert!(closed.requests().is_empty());
    let paths: Vec<_> = server.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, ["/a-one", "/h-one", "/b-one"]);
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (B_NAME, B_ONE), (H_NAME, H_ONE)])
    );
    assert_eq!(package_names(&data).len(), 3);
}

#[test]
fn helper_files_follow_the_mods_that_are_on_and_stay_on_disk() {
    let root = Scratch::new("helper-follow");
    let data = data(&root);
    let server = world();
    let hooks = [hook(server.door, H_ONE, "/h-one")];
    install_helpers(&data, &server, &alpha(server.door, A_ONE, "/a-one"), &hooks).unwrap();
    let store =
        install_helpers(&data, &server, &beta(server.door, B_ONE, "/b-one"), &hooks).unwrap();
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (B_NAME, B_ONE), (H_NAME, H_ONE)])
    );
    let a = store.installed()[0].clone();
    let store = mods::set_enabled(&data, &a, false).unwrap();
    assert_eq!(
        view_files(&data),
        pairs(&[(B_NAME, B_ONE), (H_NAME, H_ONE)])
    );
    let b = store.installed()[1].clone();
    let store = mods::set_enabled(&data, &b, false).unwrap();
    assert_eq!(view_files(&data), []);
    assert_eq!(helper_records(&data), 1);
    // A on online or offline, with A gone from any list: its needs stay with the record.
    let a = store.installed()[0].clone();
    let store = mods::set_enabled(&data, &a, true).unwrap();
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)])
    );
    let a = store.installed()[0].clone();
    let store = mods::remove(&data, &a).unwrap();
    let b = store.installed()[0].clone();
    let store = mods::remove(&data, &b).unwrap();
    assert_eq!(store.installed(), []);
    assert_eq!(view_files(&data), []);
    assert_eq!(helper_records(&data), 1);
    // A later INSTALL of A asks no server for H.
    let closed = dead_world();
    let hooks_closed = [hook(closed.door, H_ONE, "/h")];
    let before = server.requests().len();
    let store = mods::install_with(
        &quick(server.door),
        &data,
        &alpha(server.door, A_ONE, "/a-one"),
        &hooks_closed,
        &Cancel::default(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(store.installed().len(), 1);
    assert!(closed.requests().is_empty());
    let paths: Vec<_> = server.requests()[before..]
        .iter()
        .map(|r| r.path.clone())
        .collect();
    assert_eq!(paths, ["/a-one"]);
    assert_eq!(helper_records(&data), 1);
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)])
    );
}

#[test]
fn a_failed_cancelled_or_killed_install_leaves_no_mod_without_its_helper() {
    {
        let root = Scratch::new("helper-failed");
        let data = data(&root);
        let server = world();
        let dead = dead_world();
        let a = alpha(server.door, A_ONE, "/a-one");
        let hooks = [hook(dead.door, H_ONE, "/h")];
        let result = mods::install_with(
            &quick(server.door),
            &data,
            &a,
            &hooks,
            &Cancel::default(),
            &mut |_| {},
        );
        assert!(matches!(result, Err(Error::Download(_))), "{result:?}");
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
        assert_eq!(helper_records(&data), 0);
        #[cfg(target_os = "linux")]
        assert!(
            mods::active(&mods::Tools::find(data.path()).unwrap())
                .unwrap()
                .is_none()
        );
        assert_eq!(prepared(&data, &root).unwrap(), []);
    }
    {
        let root = Scratch::new("helper-cancelled");
        let data = data(&root);
        let server = world();
        let a = alpha(server.door, A_ONE, "/a-one");
        let hooks = [hook(server.door, H_ONE, "/h-one")];
        let cancel = Cancel::default();
        let mut reached = 0;
        let result = mods::install_with(
            &quick(server.door),
            &data,
            &a,
            &hooks,
            &cancel,
            &mut |progress| {
                if progress.step == super::Step::Downloading
                    && progress.total > A_ONE.len() as u64
                    && progress.done == A_ONE.len() as u64
                {
                    reached += 1;
                    if reached == 2 {
                        cancel.cancel();
                    }
                }
            },
        );
        assert!(
            matches!(
                result,
                Err(Error::Cancelled | Error::Download(FetchError::Cancelled))
            ),
            "{result:?}"
        );
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
        assert_eq!(helper_records(&data), 0);
        assert_eq!(prepared(&data, &root).unwrap(), []);
    }
    // A kill between the downloads and at each durable step after them.
    for point in INSTALL_CUTS {
        let root = Scratch::new(&format!("helper-kill-{point}"));
        let data = data(&root);
        let server = world();
        drop(data);
        interrupted(&root, server.door, "install", point, false);
        let data = open_data(&root);
        let store = Store::read(data.path()).unwrap();
        assert_eq!(store.installed().len(), usize::from(is_through(point)));
        match store.installed() {
            [] => {
                assert_eq!(view_files(&data), [], "{point}");
                assert_eq!(prepared(&data, &root).unwrap(), [], "{point}");
                assert_eq!(helper_records(&data), 0, "{point}");
            }
            [item] => {
                assert!(
                    item.matches(&alpha(server.door, A_ONE, "/a-one")),
                    "{point}"
                );
                assert_eq!(
                    view_files(&data),
                    pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)]),
                    "{point}"
                );
                assert_eq!(
                    prepared(&data, &root).unwrap(),
                    pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)]),
                    "{point}"
                );
                assert_eq!(helper_records(&data), 1, "{point}");
            }
            many => panic!("{point}: {} installed", many.len()),
        }
        let hooks = [hook(server.door, H_ONE, "/h-one")];
        install_helpers(&data, &server, &beta(server.door, B_ONE, "/b-one"), &hooks).unwrap();
        assert_tidy(&data, point);
    }
}

/// Spawns a child for each step it cuts, so it takes seconds: every end state is reopened
/// through the real start path.
#[test]
fn a_killed_removal_of_the_last_mod_that_needs_a_helper_keeps_a_whole_record() {
    for &(steps, deny) in REMOVAL_CUTS {
        for point in steps {
            let root = Scratch::new(&format!("helper-remove-{point}-{deny}"));
            let data = data(&root);
            let server = world();
            let hooks = [hook(server.door, H_ONE, "/h-one")];
            install_helpers(&data, &server, &alpha(server.door, A_ONE, "/a-one"), &hooks).unwrap();
            let store =
                install_helpers(&data, &server, &beta(server.door, B_ONE, "/b-one"), &hooks)
                    .unwrap();
            let a = store.installed()[0].clone();
            mods::remove(&data, &a).unwrap();
            let before = Store::read(data.path()).unwrap();
            let b = before.installed()[0].clone();
            drop(data);
            interrupted(&root, server.door, "remove", point, deny);
            let data = open_data(&root);
            // The store reads cleanly, at the generation before or after.
            let after = Store::read(data.path()).unwrap();
            match after.installed() {
                [] => {}
                [item] => assert_eq!(item.slot(), b.slot(), "{point}"),
                many => panic!("{point}: {} installed", many.len()),
            }
            let expected = match after.installed() {
                [] => vec![],
                _ => pairs(&[(B_NAME, B_ONE), (H_NAME, H_ONE)]),
            };
            for _ in 0..2 {
                assert_eq!(prepared(&data, &root).unwrap(), expected, "{point}");
            }
            assert_eq!(helper_records(&data), 1, "{point}");
            // A later change still works.
            if after.installed().is_empty() {
                let store =
                    install_helpers(&data, &server, &alpha(server.door, A_ONE, "/a-one"), &hooks)
                        .unwrap();
                assert_eq!(store.installed().len(), 1);
                assert_eq!(helper_records(&data), 1);
            } else {
                let item = after.installed()[0].clone();
                let left = mods::remove(&data, &item).unwrap();
                assert_eq!(left.installed(), []);
                assert_eq!(helper_records(&data), 1);
            }
            assert_tidy(&data, point);
        }
    }
}

fn import_local(data: &DataFolder, folder: &Path) -> Store {
    mods::inspect(folder)
        .unwrap()
        .import(data, &Cancel::default())
        .unwrap()
}

// ---- What a mod saves: each added mod keeps its own settings ----

/// Adds a local mod called `name` with `files`, as a person adds a folder of their own.
fn added(root: &Path, data: &DataFolder, name: &str, files: &[(&str, &[u8])]) {
    let source = root.join("added").join(name);
    for (path, bytes) in files {
        let path = source.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    import_local(data, &source);
}

/// Prepares the start of the test's build and gives the files the game loads.
fn start(data: &DataFolder, root: &Path) -> Vec<(String, Vec<u8>)> {
    prepared(data, root).unwrap()
}

/// Turns the mod called `name` on or off.
fn turn_mod(data: &DataFolder, name: &str, on: bool) {
    let store = Store::read(data.path()).unwrap();
    let item = store
        .installed()
        .iter()
        .find(|item| item.name() == name)
        .unwrap();
    mods::set_enabled(data, item, on).unwrap();
}

/// Removes the mod called `name`.
fn drop_mod(data: &DataFolder, name: &str) {
    let store = Store::read(data.path()).unwrap();
    let item = store
        .installed()
        .iter()
        .find(|item| item.name() == name)
        .unwrap();
    mods::remove(data, item).unwrap();
}

/// The folder the game loads the mods that are on from.
fn game_mods(data: &DataFolder) -> PathBuf {
    data.path().join(GAME_MODS)
}

/// Every file below `folder`, by its path in it, sorted.
fn files_below(folder: &Path) -> Vec<(String, Vec<u8>)> {
    fn visit(folder: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        for entry in entries {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let key = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let path = entry.path();
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                visit(&path, &key, out);
            } else {
                out.push((key, fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    visit(folder, "", &mut out);
    out.sort();
    out
}

/// The files that wait for local mods, by their path in the mod's own folder.
fn kept_files(root: &Path) -> Vec<(String, String)> {
    files_below(&root.join("data").join(GAME_KEPT))
        .into_iter()
        .map(|(path, bytes)| {
            let inside = path.splitn(3, '/').nth(2).unwrap().to_owned();
            (inside, String::from_utf8(bytes).unwrap())
        })
        .collect()
}

/// Two different mods that a person added have code files of one name. The new one starts with a
/// copy of the other's settings, and from then on each has its own.
#[test]
fn two_added_mods_with_one_code_name_each_keep_their_settings() {
    for code in ["main.asi", "main.dll"] {
        let root = Scratch::new(&format!("mods-one-code-{code}"));
        let data = data(&root);
        let file = game_mods(&data).join("config.ini");
        let read = || fs::read_to_string(&file).unwrap();
        added(
            &root,
            &data,
            "one",
            &[(code, b"1"), ("config.ini", b"one default")],
        );
        start(&data, &root);
        fs::write(&file, b"one set").unwrap();
        turn_mod(&data, "one", false);
        added(
            &root,
            &data,
            "two",
            &[(code, b"2"), ("config.ini", b"two default")],
        );
        start(&data, &root);
        assert_eq!(read(), "one set", "{code}: the new one starts with a copy");
        fs::write(&file, b"two set").unwrap();
        turn_mod(&data, "two", false);
        turn_mod(&data, "one", true);
        start(&data, &root);
        assert_eq!(read(), "one set", "{code}: the first one keeps its own");
        turn_mod(&data, "one", false);
        turn_mod(&data, "two", true);
        start(&data, &root);
        assert_eq!(read(), "two set", "{code}: the new one keeps its own");
    }
}

/// Of several older versions the next one takes the settings changed last.
#[test]
fn a_next_version_starts_with_the_settings_changed_last() {
    for (first, second) in [("kit-1.0", "kit-1.1"), ("kit-1.1", "kit-1.0")] {
        let root = Scratch::new(&format!("mods-changed-last-{second}"));
        let data = data(&root);
        let file = game_mods(&data).join("kit.ini");
        let now = std::time::SystemTime::now();
        for (name, text, later) in [(first, "older", 0), (second, "newer", 10)] {
            added(
                &root,
                &data,
                name,
                &[("kit.asi", name.as_bytes()), ("kit.ini", b"default")],
            );
            start(&data, &root);
            fs::write(&file, text).unwrap();
            fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(now + std::time::Duration::from_secs(later))
                .unwrap();
            turn_mod(&data, name, false);
        }
        added(
            &root,
            &data,
            "kit-1.2",
            &[("kit.asi", b"kit-1.2"), ("kit.ini", b"default")],
        );
        start(&data, &root);
        assert_eq!(fs::read_to_string(&file).unwrap(), "newer", "{second}");
    }
}

/// A person deletes a settings file to get the mod's defaults back while an older version keeps
/// changed ones.
#[test]
fn a_settings_file_deleted_by_hand_comes_back_with_the_defaults() {
    let root = Scratch::new("mods-deleted-defaults");
    let data = data(&root);
    let file = game_mods(&data).join("kit.ini");
    added(
        &root,
        &data,
        "kit-1.0",
        &[("kit.asi", b"1"), ("kit.ini", b"v1 default")],
    );
    start(&data, &root);
    fs::write(&file, b"set").unwrap();
    drop_mod(&data, "kit-1.0");
    added(
        &root,
        &data,
        "kit-1.1",
        &[("kit.asi", b"2"), ("kit.ini", b"v2 default")],
    );
    start(&data, &root);
    fs::remove_file(&file).unwrap();
    start(&data, &root);
    assert_eq!(fs::read_to_string(&file).unwrap(), "v2 default");
    turn_mod(&data, "kit-1.1", false);
    start(&data, &root);
    turn_mod(&data, "kit-1.1", true);
    start(&data, &root);
    assert_eq!(fs::read_to_string(&file).unwrap(), "v2 default");
}

/// Two files of one folder wait, each under the letters that the mod in its place gave the folder.
#[test]
fn files_that_wait_in_two_spellings_of_their_folder_both_come_back() {
    for (two, three) in [("Conf/x.ini", "conf/y.ini"), ("conf/x.ini", "Conf/y.ini")] {
        let root = Scratch::new(&format!("mods-two-spellings-{}", two.replace('/', "-")));
        let data = data(&root);
        let folder = game_mods(&data).join("Conf");
        added(
            &root,
            &data,
            "one",
            &[
                ("one.asi", b"1"),
                ("Conf/x.ini", b"default"),
                ("Conf/y.ini", b"default"),
            ],
        );
        start(&data, &root);
        fs::write(folder.join("x.ini"), b"x set").unwrap();
        fs::write(folder.join("y.ini"), b"y set").unwrap();
        turn_mod(&data, "one", false);
        for (name, code, file) in [("two", "two.asi", two), ("three", "three.asi", three)] {
            added(&root, &data, name, &[(code, b"code"), (file, b"other")]);
            start(&data, &root);
            turn_mod(&data, name, false);
        }
        turn_mod(&data, "one", true);
        start(&data, &root);
        assert_eq!(
            ["x.ini", "y.ini"].map(|name| fs::read_to_string(folder.join(name)).unwrap()),
            ["x set", "y set"],
            "{two} {three}"
        );
    }
}

/// A file already lies in the place where a mod's changed file is to wait.
#[test]
fn a_changed_file_never_replaces_one_that_waits() {
    #[cfg(target_os = "linux")]
    let denied_cases: &[bool] = &[false, true];
    #[cfg(not(target_os = "linux"))]
    let denied_cases: &[bool] = &[false];
    for &denied in denied_cases {
        let root = Scratch::new(&format!("mods-kept-occupied-{denied}"));
        let data = data(&root);
        let file = game_mods(&data).join("config.ini");
        added(
            &root,
            &data,
            "one",
            &[("one.asi", b"1"), ("config.ini", b"one default")],
        );
        start(&data, &root);
        fs::write(&file, b"set").unwrap();
        let place = fs::read_dir(data.path().join(GAME_KEPT))
            .unwrap()
            .flat_map(|code| fs::read_dir(code.unwrap().path()).unwrap())
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::write(place.join("config.ini"), b"put back by hand").unwrap();
        turn_mod(&data, "one", false);
        added(
            &root,
            &data,
            "two",
            &[("two.asi", b"2"), ("config.ini", b"two default")],
        );
        #[cfg(target_os = "linux")]
        if denied {
            fault::deny(
                RenameFlags::NOREPLACE.union(RenameFlags::EXCHANGE),
                Errno::INVAL,
            );
        }
        let played = prepared(&data, &root);
        #[cfg(target_os = "linux")]
        fault::reset();
        assert!(played.is_ok(), "{denied}: {played:?}");
        assert_eq!(
            kept_files(&root),
            [("config.ini".to_owned(), "put back by hand".to_owned())],
            "{denied}"
        );
        assert_eq!(
            fs::read(data.path().join(GAME_ASIDE).join("config.ini")).unwrap(),
            b"set",
            "{denied}"
        );
    }
}

#[test]
fn a_local_copy_of_a_helpers_file_wins_and_the_helper_returns_when_it_goes() {
    let root = Scratch::new("helper-local");
    let data = data(&root);
    let server = world();
    let hooks = [hook(server.door, H_ONE, "/h-one")];
    let a = alpha(server.door, A_ONE, "/a-one");
    let local_folder = root.join("local");
    fs::create_dir_all(&local_folder).unwrap();
    fs::write(local_folder.join(H_NAME), b"local hook").unwrap();
    let store = import_local(&data, &local_folder);
    let local = store.installed()[0].clone();
    assert!(local.enabled());
    assert_eq!(view_files(&data), pairs(&[(H_NAME, b"local hook")]));
    let store = install_helpers(&data, &server, &a, &hooks).unwrap();
    let a_item = store
        .installed()
        .iter()
        .find(|item| !item.is_local())
        .unwrap()
        .clone();
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (H_NAME, b"local hook")])
    );
    assert!(store.conflicts(&a_item).is_empty());
    assert!(store.conflicts(&local).is_empty());
    // L off: H's file takes its place in that same change.
    let store = mods::set_enabled(&data, &local, false).unwrap();
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)])
    );
    assert!(store.conflicts(&local).is_empty());
    // L on again, then removed: H's file takes its place in that change too.
    let local = store
        .installed()
        .iter()
        .find(|item| item.is_local())
        .unwrap()
        .clone();
    let store = mods::set_enabled(&data, &local, true).unwrap();
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (H_NAME, b"local hook")])
    );
    let local = store
        .installed()
        .iter()
        .find(|item| item.is_local())
        .unwrap()
        .clone();
    let store = mods::remove(&data, &local).unwrap();
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)])
    );
    assert!(store.conflicts(&store.installed()[0]).is_empty());

    // A and H on, then L added: L is on, its file is loaded.
    let root = Scratch::new("helper-local-added");
    let data = open_data(&root);
    let server = world();
    let hooks = [hook(server.door, H_ONE, "/h-one")];
    install_helpers(&data, &server, &alpha(server.door, A_ONE, "/a-one"), &hooks).unwrap();
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)])
    );
    let folder = root.join("local");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(H_NAME), b"local hook").unwrap();
    let store = import_local(&data, &folder);
    let local = store
        .installed()
        .iter()
        .find(|i| i.is_local())
        .unwrap()
        .clone();
    assert!(local.enabled());
    assert_eq!(
        view_files(&data),
        pairs(&[(A_NAME, A_ONE), (H_NAME, b"local hook")])
    );
    assert!(store.conflicts(&local).is_empty());
    assert!(store.installed().iter().all(mods::Installed::enabled));
}

#[test]
fn two_mods_bringing_one_file_keep_both_packages_and_the_second_goes_on_later() {
    let root = Scratch::new("mod-conflict");
    let data = data(&root);
    let server = world();
    let first = mod_entry(
        "alpha",
        "Alpha",
        &[],
        vec![file_at(
            address(server.door, "/a-one"),
            A_ONE,
            &["Shared.dll"],
        )],
    );
    let second = mod_entry(
        "beta",
        "Beta",
        &[],
        vec![file_at(
            address(server.door, "/b-one"),
            B_ONE,
            &["Shared.dll"],
        )],
    );
    install_helpers(&data, &server, &first, &[]).unwrap();
    let store = install_helpers(&data, &server, &second, &[]).unwrap();
    let [one, two] = store.installed() else {
        panic!("both packages stay")
    };
    assert!(one.enabled());
    assert!(!two.enabled());
    let clashes = store.conflicts(two);
    assert_eq!(
        clashes
            .iter()
            .map(|clash| (clash.owner.name(), clash.path))
            .collect::<Vec<_>>(),
        [("Alpha", "Shared.dll")]
    );
    assert_eq!(two.name(), "Beta");
    assert_eq!(
        fs::read(one.folder(&data).join("Shared.dll")).unwrap(),
        A_ONE
    );
    assert_eq!(
        fs::read(two.folder(&data).join("Shared.dll")).unwrap(),
        B_ONE
    );
    assert_eq!(view_files(&data), pairs(&[("Shared.dll", A_ONE)]));
    assert!(matches!(
        mods::set_enabled(&data, two, true),
        Err(Error::Conflict)
    ));
    let store = mods::set_enabled(&data, one, false).unwrap();
    let store = mods::set_enabled(&data, &store.installed()[1], true).unwrap();
    assert_eq!(view_files(&data), pairs(&[("Shared.dll", B_ONE)]));
    assert!(
        store.installed()[0]
            .folder(&data)
            .join("Shared.dll")
            .is_file()
    );
}

/// Spawns a child for each durable step it cuts, so it takes seconds: the old or the new pair
/// must be reopened through the real start path.
#[test]
fn an_update_replaces_the_mod_and_helper_in_one_switch() {
    let new_files = || pairs(&[(A_NAME, A_TWO), (H_NAME, H_TWO)]);
    let old_files = || pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)]);
    // A on: loaded at once.
    {
        let root = Scratch::new("update-on");
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        let old = install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        assert!(old.waits(&a_two, &hooks_two));
        assert!(!old.waits(&a_one, &hooks_one));
        let before = server.requests().len();
        let store = install_helpers(&data, &server, &a_two, &hooks_two).unwrap();
        assert_eq!(store.installed().len(), 1);
        assert!(store.installed()[0].enabled());
        assert!(store.installed()[0].matches(&a_two));
        assert!(!store.waits(&a_two, &hooks_two));
        assert!(store.waits(&a_one, &hooks_one));
        let paths: Vec<_> = server.requests()[before..]
            .iter()
            .map(|request| request.path.clone())
            .collect();
        assert_eq!(paths, ["/a-two", "/h-two"]);
        assert_eq!(helper_records(&data), 1);
        assert_eq!(view_files(&data), new_files());
        assert_eq!(prepared(&data, &root).unwrap(), new_files());
        assert_eq!(
            fs::read(store.installed()[0].folder(&data).join(A_NAME)).unwrap(),
            A_TWO
        );
        assert_eq!(fs::read(helper_file(&data, H_NAME)).unwrap(), H_TWO);
    }
    // A off: the switch stays off, and turning it on loads the new bytes.
    {
        let root = Scratch::new("update-off");
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        let store = install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        let item = store.installed()[0].clone();
        mods::set_enabled(&data, &item, false).unwrap();
        let store = install_helpers(&data, &server, &a_two, &hooks_two).unwrap();
        assert!(!store.installed()[0].enabled());
        assert!(store.installed()[0].matches(&a_two));
        assert_eq!(view_files(&data), []);
        let item = store.installed()[0].clone();
        mods::set_enabled(&data, &item, true).unwrap();
        assert_eq!(view_files(&data), new_files());
    }
    // L on: its own copy stays loaded; turning it off loads the new helper.
    {
        let root = Scratch::new("update-local");
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        let folder = root.join("local");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(H_NAME), b"local hook").unwrap();
        let store = import_local(&data, &folder);
        let local = store
            .installed()
            .iter()
            .find(|item| item.is_local())
            .unwrap()
            .clone();
        let store = install_helpers(&data, &server, &a_two, &hooks_two).unwrap();
        assert_eq!(
            view_files(&data),
            pairs(&[(A_NAME, A_TWO), (H_NAME, b"local hook")])
        );
        assert!(store.conflicts(&local).is_empty());
        mods::set_enabled(&data, &local, false).unwrap();
        assert_eq!(view_files(&data), new_files());
    }
    // A failed download, a cancel and a kill at each durable step leave the old or the new pair.
    {
        let root = Scratch::new("update-failed");
        let data = data(&root);
        let (server, bad) = gated();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        let old = install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        bad.store(true, Ordering::Release);
        let result = install_helpers(&data, &server, &a_two, &hooks_two);
        assert!(matches!(result, Err(Error::Download(_))), "{result:?}");
        assert_eq!(Store::read(data.path()).unwrap(), old);
        assert_eq!(view_files(&data), old_files());
        bad.store(false, Ordering::Release);
        let store = install_helpers(&data, &server, &a_two, &hooks_two).unwrap();
        assert!(!store.waits(&a_two, &hooks_two));
        assert_eq!(view_files(&data), new_files());
    }
    {
        let root = Scratch::new("update-cancelled");
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        let old = install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        let cancel = Cancel::default();
        let mut reached = 0;
        let result = mods::install_with(
            &quick(server.door),
            &data,
            &a_two,
            &hooks_two,
            &cancel,
            &mut |progress| {
                if progress.step == super::Step::Downloading
                    && progress.total > A_TWO.len() as u64
                    && progress.done == A_TWO.len() as u64
                {
                    reached += 1;
                    if reached == 2 {
                        cancel.cancel();
                    }
                }
            },
        );
        assert!(
            matches!(
                result,
                Err(Error::Cancelled | Error::Download(FetchError::Cancelled))
            ),
            "{result:?}"
        );
        assert_eq!(Store::read(data.path()).unwrap(), old);
        assert_eq!(view_files(&data), old_files());
        let store = install_helpers(&data, &server, &a_two, &hooks_two).unwrap();
        assert!(!store.waits(&a_two, &hooks_two));
        assert_eq!(view_files(&data), new_files());
    }
    for point in UPDATE_CUTS {
        let root = Scratch::new(&format!("update-kill-{point}"));
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        drop(data);
        interrupted(&root, server.door, "update", point, false);
        let data = open_data(&root);
        let after = Store::read(data.path()).unwrap();
        let old = !after.waits(&a_one, &hooks_one);
        let new = !after.waits(&a_two, &hooks_two);
        assert_ne!(old, new, "{point}: a mixture");
        assert_eq!(old, !is_through(point), "{point}");
        let expected = if old { old_files() } else { new_files() };
        assert_eq!(view_files(&data), expected, "{point}");
        assert_eq!(prepared(&data, &root).unwrap(), expected, "{point}");
        assert_eq!(helper_records(&data), 1, "{point}");
        if old {
            let store = install_helpers(&data, &server, &a_two, &hooks_two).unwrap();
            assert!(!store.waits(&a_two, &hooks_two), "{point}");
            assert_eq!(view_files(&data), new_files(), "{point}");
        } else {
            let item = after.installed()[0].clone();
            mods::set_enabled(&data, &item, false).unwrap();
            assert_eq!(view_files(&data), [], "{point}");
        }
        assert_tidy(&data, point);
    }
}

#[test]
fn an_update_downloads_only_what_is_missing_and_handles_a_new_need_and_a_conflict() {
    // A later list changes only H: one press on A downloads H alone and clears both cards.
    {
        let root = Scratch::new("update-helper");
        let data = data(&root);
        let server = world();
        let a = alpha(server.door, A_ONE, "/a-one");
        let b = beta(server.door, B_ONE, "/b-one");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        install_helpers(&data, &server, &a, &hooks_one).unwrap();
        let store = install_helpers(&data, &server, &b, &hooks_one).unwrap();
        let slots: Vec<String> = store
            .installed()
            .iter()
            .map(|item| item.slot().to_owned())
            .collect();
        assert!(store.waits(&a, &hooks_two));
        assert!(store.waits(&b, &hooks_two));
        let before = server.requests().len();
        let store = install_helpers(&data, &server, &a, &hooks_two).unwrap();
        let paths: Vec<_> = server.requests()[before..]
            .iter()
            .map(|request| request.path.clone())
            .collect();
        assert_eq!(paths, ["/h-two"]);
        assert!(!store.waits(&a, &hooks_two));
        assert!(!store.waits(&b, &hooks_two));
        assert_eq!(
            store
                .installed()
                .iter()
                .map(|item| item.slot().to_owned())
                .collect::<Vec<_>>(),
            slots
        );
        assert!(store.installed().iter().all(mods::Installed::enabled));
        assert_eq!(
            view_files(&data),
            pairs(&[(A_NAME, A_ONE), (B_NAME, B_ONE), (H_NAME, H_TWO)])
        );
        assert_eq!(helper_records(&data), 1);
    }
    // A later list adds H to the needs of an installed C: UPDATE gets H.
    {
        let root = Scratch::new("update-needs");
        let data = data(&root);
        let server = world();
        let c_one = mod_entry(
            "gamma",
            "Gamma",
            &[],
            vec![file_at(
                address(server.door, "/a-two"),
                A_TWO,
                &["Gamma.asi"],
            )],
        );
        let c_two = mod_entry(
            "gamma",
            "Gamma",
            &[H_ID],
            vec![file_at(
                address(server.door, "/a-two"),
                A_TWO,
                &["Gamma.asi"],
            )],
        );
        let hooks = [hook(server.door, H_ONE, "/h-one")];
        let store = install_helpers(&data, &server, &c_one, &[]).unwrap();
        assert!(!store.waits(&c_one, &[]));
        assert!(store.waits(&c_two, &hooks));
        let slot = store.installed()[0].slot().to_owned();
        let before = server.requests().len();
        let store = install_helpers(&data, &server, &c_two, &hooks).unwrap();
        let paths: Vec<_> = server.requests()[before..]
            .iter()
            .map(|request| request.path.clone())
            .collect();
        assert_eq!(paths, ["/h-one"]);
        assert!(!store.waits(&c_two, &hooks));
        assert_eq!(store.installed()[0].slot(), slot.as_str());
        assert!(store.installed()[0].enabled());
        assert_eq!(
            view_files(&data),
            pairs(&[("Gamma.asi", A_TWO), (H_NAME, H_ONE)])
        );
        let item = store.installed()[0].clone();
        mods::set_enabled(&data, &item, false).unwrap();
        assert_eq!(view_files(&data), []);
    }
    // New files of A meet a file of D, which is on: the new version is installed, off.
    {
        let root = Scratch::new("update-conflict");
        let data = data(&root);
        let server = world();
        let d = mod_entry(
            "delta",
            "Delta",
            &[],
            vec![file_at(
                address(server.door, "/a-one"),
                A_ONE,
                &["Shared.dll"],
            )],
        );
        let a_one = mod_entry(
            "alpha",
            "Alpha",
            &[],
            vec![file_at(address(server.door, "/a-one"), A_ONE, &[A_NAME])],
        );
        let a_two = mod_entry(
            "alpha",
            "Alpha",
            &[],
            vec![file_at(
                address(server.door, "/a-two"),
                A_TWO,
                &["Shared.dll"],
            )],
        );
        install_helpers(&data, &server, &d, &[]).unwrap();
        let store = install_helpers(&data, &server, &a_one, &[]).unwrap();
        assert!(store.installed()[1].enabled());
        let store = install_helpers(&data, &server, &a_two, &[]).unwrap();
        let item = &store.installed()[1];
        assert!(!item.enabled());
        assert!(item.matches(&a_two));
        assert_eq!(item.name(), "Alpha");
        let clashes = store.conflicts(item);
        assert_eq!(
            clashes
                .iter()
                .map(|clash| (clash.owner.name(), clash.path))
                .collect::<Vec<_>>(),
            [("Delta", "Shared.dll")]
        );
        assert_eq!(view_files(&data), pairs(&[("Shared.dll", A_ONE)]));
        assert_eq!(
            fs::read(item.folder(&data).join("Shared.dll")).unwrap(),
            A_TWO
        );
        let d_item = store.installed()[0].clone();
        mods::set_enabled(&data, &d_item, false).unwrap();
        mods::set_enabled(&data, item, true).unwrap();
        assert_eq!(view_files(&data), pairs(&[("Shared.dll", A_TWO)]));
    }
}

#[test]
fn a_changed_helper_refuses_play_while_needed_and_install_restores_it() {
    let root = Scratch::new("helper-edited");
    let data = data(&root);
    let server = world();
    let a_one = alpha(server.door, A_ONE, "/a-one");
    let hooks = [hook(server.door, H_ONE, "/h-one")];
    let store = install_helpers(&data, &server, &a_one, &hooks).unwrap();
    let item = store.installed()[0].clone();
    assert_eq!(
        prepared(&data, &root).unwrap(),
        pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)])
    );
    let file = helper_file(&data, H_NAME);
    fs::write(&file, b"hacked hook").unwrap();
    let refused = || match prepared(&data, &root) {
        Err(Error::Helper { name }) => name,
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(), H_DISPLAY);
    assert!(matches!(
        view(&data),
        Err(Error::Helper { name }) if name == H_DISPLAY
    ));
    // Turning A off works and Play starts; turning it on refuses again.
    let store = mods::set_enabled(&data, &item, false).unwrap();
    assert_eq!(prepared(&data, &root).unwrap(), []);
    let item = store.installed()[0].clone();
    assert!(matches!(
        mods::set_enabled(&data, &item, true),
        Err(Error::Helper { name }) if name == H_DISPLAY
    ));
    // Remove A, INSTALL A: H is whole again.
    let store = mods::remove(&data, &item).unwrap();
    assert_eq!(store.installed(), []);
    assert_eq!(prepared(&data, &root).unwrap(), []);
    let store = install_helpers(&data, &server, &a_one, &hooks).unwrap();
    assert_eq!(store.installed().len(), 1);
    let restored = helper_file(&data, H_NAME);
    assert_eq!(fs::read(&restored).unwrap(), H_ONE);
    assert_eq!(
        prepared(&data, &root).unwrap(),
        pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)])
    );
}

/// On Windows the likely thief of a file is a virus scanner, and both refusals of a start say so.
#[test]
fn a_file_that_is_gone_is_blamed_on_an_antivirus_on_windows_alone() {
    let root = Scratch::new("mod-gone");
    let data = data(&root);
    let server = world();
    let hooks = [hook(server.door, H_ONE, "/h-one")];
    let store =
        install_helpers(&data, &server, &alpha(server.door, A_ONE, "/a-one"), &hooks).unwrap();
    for (file, is_right) in [
        (
            store.installed()[0].folder(&data).join(A_NAME),
            (|error| matches!(error, Error::Missing { .. })) as fn(&Error) -> bool,
        ),
        (helper_file(&data, H_NAME), |error| {
            matches!(error, Error::Helper { .. })
        }),
    ] {
        let saved = root.join("saved");
        fs::rename(&file, &saved).unwrap();
        let error = prepared(&data, &root).unwrap_err();
        assert!(is_right(&error), "{error:?}");
        assert_eq!(
            error.to_string().contains("antivirus"),
            cfg!(windows),
            "{error}"
        );
        fs::rename(&saved, &file).unwrap();
    }
    prepared(&data, &root).unwrap();
}

/// A person's file in a package that a cut update left behind keeps the whole folder.
#[cfg(windows)]
#[test]
fn a_persons_file_in_a_package_left_by_a_cut_stays_with_everything_beside_it() {
    let root = Scratch::new("update-notes");
    let data = data(&root);
    let server = world();
    let hooks_one = [hook(server.door, H_ONE, "/h-one")];
    let a_one = alpha(server.door, A_ONE, "/a-one");
    let old = install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
    let package = old.installed()[0].folder(&data);
    let helper = helper_file(&data, H_NAME);
    drop(data);
    interrupted(&root, server.door, "update", "renamed", false);
    fs::write(package.join("notes.txt"), b"mine").unwrap();
    let data = open_data(&root);
    let store = Store::read(data.path()).unwrap();
    mods::set_enabled(&data, &store.installed()[0], false).unwrap();
    assert_eq!(fs::read(package.join("notes.txt")).unwrap(), b"mine");
    assert_eq!(fs::read(package.join(A_NAME)).unwrap(), A_ONE);
    assert!(!helper.try_exists().unwrap());
}

/// An update replaces a listed mod whose package a person edited: the old folder stays whole,
/// also when the update is cut between its list's removal and the rename, or right after the
/// rename, and a later change runs.
#[cfg(windows)]
#[test]
fn an_edited_listed_package_an_update_replaces_stays_whole_after_a_cut() {
    for (point, again) in [("written", true), ("renamed", false)] {
        let root = Scratch::new(&format!("update-edited-cut-{point}"));
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        let old = install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        let package = old.installed()[0].folder(&data);
        fs::write(package.join(A_NAME), b"mine").unwrap();
        drop(data);
        interrupted(&root, server.door, "update", point, false);
        let data = open_data(&root);
        let expected = if again {
            install_helpers(&data, &server, &a_two, &hooks_two).unwrap();
            pairs(&[(A_NAME, A_TWO), (H_NAME, H_TWO)])
        } else {
            install_helpers(
                &data,
                &server,
                &beta(server.door, B_ONE, "/b-one"),
                &hooks_two,
            )
            .unwrap();
            pairs(&[(A_NAME, A_TWO), (B_NAME, B_ONE), (H_NAME, H_TWO)])
        };
        assert_eq!(prepared(&data, &root).unwrap(), expected, "{point}");
        assert_eq!(fs::read(package.join(A_NAME)).unwrap(), b"mine", "{point}");
    }
}

/// `tools` may be a junction to another drive. A change that began in one folder is refused once
/// the junction leads to another, and neither gets a mod.
#[cfg(windows)]
#[test]
fn a_tools_junction_is_followed_and_one_that_moves_during_a_change_refuses_it() {
    let root = Scratch::new("tools-junction");
    let data = data(&root);
    let [first, second] = ["first", "second"].map(|name| root.join(name));
    for folder in [&first, &second] {
        fs::create_dir_all(folder).unwrap();
    }
    let link = data.path().join("tools");
    junction::create(&first, &link).unwrap();
    let server = Server::of(b"first");
    let entry = package(&server, b"first", Kind::Plain, &["kit.asi"]);
    let mut moved = false;
    let result = mods::install_with(
        &quick(server.door),
        &data,
        &entry,
        &[],
        &Cancel::default(),
        &mut |progress| {
            if progress.step == super::Step::Checking && !moved {
                fs::remove_dir(&link).unwrap();
                junction::create(&second, &link).unwrap();
                moved = true;
            }
        },
    );
    assert!(moved);
    assert!(matches!(result, Err(Error::MovedTools)), "{result:?}");
    assert_eq!(fs::read_dir(&second).unwrap().count(), 0);
    let names = |folder: &Path| -> Vec<String> {
        fs::read_dir(folder.join(".mods-windows"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(names(&first), ["installed.json"]);
    let store = install(&data, &server, &entry).unwrap();
    assert_eq!(view_files(&data), pairs(&[("kit.asi", b"first")]));
    assert_eq!(names(&second).len(), 3);
    mods::remove(&data, &store.installed()[0]).unwrap();
    assert_eq!(names(&second), ["installed.json"]);

    fs::remove_dir(&second).unwrap_err();
    fs::rename(&second, root.join("away")).unwrap();
    assert!(matches!(
        Store::read(data.path()),
        Err(Error::LostTools { link: at, .. }) if at == link
    ));
    // A junction in a circle.
    fs::remove_dir(&link).unwrap();
    fs::create_dir_all(&link).unwrap();
    let back = root.join("back");
    junction::create(&link, &back).unwrap();
    fs::remove_dir(&link).unwrap();
    junction::create(&back, &link).unwrap();
    assert!(matches!(
        Store::read(data.path()),
        Err(Error::Linked(at)) if at == link
    ));
}

/// An update killed on a drive that cannot exchange two folders.
#[cfg(target_os = "linux")]
#[test]
fn an_update_killed_without_an_exchange_leaves_one_pair() {
    for action in ["install", "update"] {
        for point in ["pending", "detached", "reserved", "linked", "committed"] {
            if action == "install" && point == "detached" {
                continue;
            }
            let root = Scratch::new(&format!("probe-{action}-{point}"));
            let data = data(&root);
            let server = world();
            let a_one = alpha(server.door, A_ONE, "/a-one");
            let a_two = alpha(server.door, A_TWO, "/a-two");
            let hooks_one = [hook(server.door, H_ONE, "/h-one")];
            let hooks_two = [hook(server.door, H_TWO, "/h-two")];
            if action == "update" {
                install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
                prepared(&data, &root).unwrap();
            }
            drop(data);
            interrupted(&root, server.door, action, point, true);
            let data = open_data(&root);
            let one = pairs(&[(A_NAME, A_ONE), (H_NAME, H_ONE)]);
            let two = pairs(&[(A_NAME, A_TWO), (H_NAME, H_TWO)]);
            let found = prepared(&data, &root).unwrap();
            let allowed = if action == "update" {
                [one, two.clone()]
            } else {
                [Vec::new(), one]
            };
            assert!(allowed.contains(&found), "{action} {point}: {found:?}");
            let store =
                install_helpers(&data, &server, &a_two, &hooks_two).or_else(|error| match error {
                    Error::Installed => Store::read(data.path()),
                    error => Err(error),
                });
            assert!(!store.unwrap().waits(&a_two, &hooks_two));
            assert_eq!(prepared(&data, &root).unwrap(), two, "{action} {point}");
        }
    }
}

/// The first change on the old launcher's records is a removal, and it is killed.
#[cfg(target_os = "linux")]
#[test]
fn a_killed_removal_on_the_old_records_keeps_or_removes_the_mod_whole() {
    for (points, deny) in [
        (
            &[
                "write",
                "sync",
                "rename",
                "published",
                "noted",
                "cleanup",
                "removed",
            ][..],
            false,
        ),
        (
            &["pending", "detached", "reserved", "linked", "committed"][..],
            true,
        ),
    ] {
        for point in points {
            for numbered in [false, true] {
                let root = Scratch::new(&format!("probe-old-{point}-{numbered}"));
                let data = data(&root);
                let server = world();
                let mut a = alpha(server.door, A_ONE, "/a-one");
                a.needs.clear();
                install(&data, &server, &a).unwrap();
                let index = data.path().join(INDEX);
                let mut value: serde_json::Value =
                    serde_json::from_str(&fs::read_to_string(&index).unwrap()).unwrap();
                let top = value.as_object_mut().unwrap();
                top.remove("helpers");
                top.remove("format");
                if numbered {
                    top.insert("format".to_owned(), 1.into());
                }
                top["installed"][0].as_object_mut().unwrap().remove("needs");
                fs::write(&index, value.to_string()).unwrap();
                drop(data);
                interrupted(&root, server.door, "remove", point, deny);
                let data = open_data(&root);
                let found = prepared(&data, &root).unwrap();
                let store = Store::read(data.path()).unwrap();
                match store.installed() {
                    [] => assert_eq!(found, [], "{point}"),
                    [item] => {
                        assert_eq!(found, pairs(&[(A_NAME, A_ONE)]), "{point}");
                        assert!(item.matches(&a), "{point}");
                        assert_eq!(mods::remove(&data, item).unwrap().installed(), []);
                    }
                    many => panic!("{point}: {}", many.len()),
                }
            }
        }
    }
}

fn package_names(data: &DataFolder) -> Vec<String> {
    let mut names = store_names(data);
    names.retain(|name| name.starts_with("pkg-") && !name.contains(".json"));
    names
}

fn helper_slot(data: &DataFolder) -> String {
    index_value(data).expect("an index")["helpers"][0]["slot"]
        .as_str()
        .expect("a helper slot")
        .to_owned()
}

/// An update and a helper got anew delete the package folders they replace; one holding a file
/// SixStar did not record stays whole.
#[test]
fn an_update_and_a_helper_got_anew_delete_the_replaced_packages() {
    // An update of the mod and its helper leaves one package folder for each.
    {
        let root = Scratch::new("update-package");
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        let old = install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        let old_slot = old.installed()[0].slot().to_owned();
        let old_helper = helper_slot(&data);
        assert_eq!(package_names(&data).len(), 2);
        let store = install_helpers(&data, &server, &a_two, &hooks_two).unwrap();
        let new_slot = store.installed()[0].slot().to_owned();
        let new_helper = helper_slot(&data);
        assert_ne!(new_slot, old_slot);
        assert_ne!(new_helper, old_helper);
        let mut expected = vec![new_slot, new_helper];
        expected.sort();
        assert_eq!(package_names(&data), expected);
    }
    // A helper got anew replaces only its package.
    {
        let root = Scratch::new("helper-anew");
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let hooks = [hook(server.door, H_ONE, "/h-one")];
        let store = install_helpers(&data, &server, &a_one, &hooks).unwrap();
        let mod_slot = store.installed()[0].slot().to_owned();
        let old_helper = helper_slot(&data);
        fs::write(helper_file(&data, H_NAME), b"changed hook").unwrap();
        let store = install_helpers(&data, &server, &a_one, &hooks).unwrap();
        let new_helper = helper_slot(&data);
        assert_eq!(store.installed()[0].slot(), mod_slot.as_str());
        assert_ne!(new_helper, old_helper);
        let mut expected = vec![mod_slot, new_helper];
        expected.sort();
        assert_eq!(package_names(&data), expected);
        assert_eq!(fs::read(helper_file(&data, H_NAME)).unwrap(), H_ONE);
    }
    // A replaced package with a file SixStar did not record is left alone.
    {
        let root = Scratch::new("update-unrecorded");
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        let old = install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        let old_package = old.installed()[0].folder(&data);
        fs::write(old_package.join("mine.txt"), b"mine").unwrap();
        let old_helper = helper_slot(&data);
        let store = install_helpers(&data, &server, &a_two, &hooks_two).unwrap();
        assert_eq!(fs::read(old_package.join(A_NAME)).unwrap(), A_ONE);
        assert_eq!(fs::read(old_package.join("mine.txt")).unwrap(), b"mine");
        assert!(
            !data
                .path()
                .join(STORE)
                .join(&old_helper)
                .try_exists()
                .unwrap()
        );
        let mut expected = vec![
            store.installed()[0].slot().to_owned(),
            helper_slot(&data),
            old.installed()[0].slot().to_owned(),
        ];
        expected.sort();
        assert_eq!(package_names(&data), expected);
        assert_eq!(
            view_files(&data),
            pairs(&[(A_NAME, A_TWO), (H_NAME, H_TWO)])
        );
    }
}

/// Killed while the replaced package folders are deleted, the next start loads the new pair.
#[test]
fn a_kill_while_the_replaced_packages_are_deleted_loads_the_new_pair() {
    let new_files = || pairs(&[(A_NAME, A_TWO), (H_NAME, H_TWO)]);
    for point in CLEANUP_CUTS {
        let root = Scratch::new(&format!("update-discard-{point}"));
        let data = data(&root);
        let server = world();
        let a_one = alpha(server.door, A_ONE, "/a-one");
        let a_two = alpha(server.door, A_TWO, "/a-two");
        let hooks_one = [hook(server.door, H_ONE, "/h-one")];
        let hooks_two = [hook(server.door, H_TWO, "/h-two")];
        install_helpers(&data, &server, &a_one, &hooks_one).unwrap();
        drop(data);
        interrupted(&root, server.door, "update", point, false);
        let data = open_data(&root);
        let store = Store::read(data.path()).unwrap();
        assert!(!store.waits(&a_two, &hooks_two), "{point}");
        assert_eq!(view_files(&data), new_files(), "{point}");
        assert_eq!(prepared(&data, &root).unwrap(), new_files(), "{point}");
        let package = store.installed()[0].folder(&data);
        assert_eq!(fs::read(package.join(A_NAME)).unwrap(), A_TWO, "{point}");
        assert_eq!(
            fs::read(helper_file(&data, H_NAME)).unwrap(),
            H_TWO,
            "{point}"
        );
        mods::remove(&data, &store.installed()[0]).unwrap();
        assert_eq!(view_files(&data), [], "{point}");
        assert_tidy(&data, point);
    }
}

/// Answers each path with the path itself.
fn echo() -> Server {
    Server::start(|_, request, stream| server::send_whole(stream, request.path.as_bytes()))
}

/// A listed mod whose files are `(path on the server, installed name)`.
fn listed(server: &Server, id: &str, files: &[(&str, &str)]) -> Mod {
    let files = files
        .iter()
        .map(|(path, name)| file_at(address(server.door, path), path.as_bytes(), &[name]))
        .collect();
    mod_entry(id, id, &[], files)
}

fn named(data: &DataFolder, id: &str) -> mods::Installed {
    Store::read(data.path())
        .unwrap()
        .listed(id)
        .unwrap()
        .clone()
}

fn game_file(data: &DataFolder, name: &str) -> String {
    let path = data.path().join(GAME_MODS).join(name);
    fs::read_to_string(path).unwrap_or_else(|error| format!("<{:?}>", error.kind()))
}

/// A listed mod updated while it is off finds a changed file in whatever letters it waits.
#[test]
fn a_listed_update_while_off_finds_its_changed_file() {
    let mut seen = Vec::new();
    for (old, new) in [("config.ini", "config.ini"), ("Config.ini", "config.ini")] {
        for (changed, waits) in [(true, false), (false, false), (true, true), (false, true)] {
            let root = Scratch::new(&format!("listed-spell-{old}-{changed}-{waits}"));
            let data = data(&root);
            let server = echo();
            let one = listed(&server, "one", &[("/a1", "one.asi"), ("/c1", old)]);
            let next = listed(&server, "one", &[("/a2", "one.asi"), ("/c2", new)]);
            let two = listed(&server, "two", &[("/b1", "two.asi"), ("/d1", old)]);
            install(&data, &server, &one).unwrap();
            prepared(&data, &root).unwrap();
            if changed {
                fs::write(data.path().join(GAME_MODS).join(old), "set").unwrap();
            }
            mods::set_enabled(&data, &named(&data, "one"), false).unwrap();
            if waits {
                install(&data, &server, &two).unwrap();
            }
            prepared(&data, &root).unwrap();
            let before = named(&data, "one").folder(&data);
            install(&data, &server, &next).unwrap();
            assert!(!before.exists());
            assert_eq!(package_names(&data).len(), 1 + usize::from(waits));
            prepared(&data, &root).unwrap();
            if waits {
                assert_eq!(game_file(&data, old), "/d1");
                mods::set_enabled(&data, &named(&data, "two"), false).unwrap();
            }
            mods::set_enabled(&data, &named(&data, "one"), true).unwrap();
            prepared(&data, &root).unwrap();
            let right = if changed { "set" } else { "/c2" };
            seen.push((old, changed, waits, game_file(&data, new), right));
        }
    }
    assert!(seen.iter().all(|row| row.3 == row.4), "{seen:?}");
}

/// An update leaves a listed mod's package that the person edited on disk.
#[test]
fn an_update_keeps_a_listed_package_edited_by_hand() {
    let root = Scratch::new("update-hand-edited");
    let data = data(&root);
    let server = echo();
    let one = listed(&server, "one", &[("/a1", "one.asi"), ("/c1", "config.ini")]);
    let next = listed(&server, "one", &[("/a2", "one.asi"), ("/c2", "config.ini")]);
    install(&data, &server, &one).unwrap();
    let old = named(&data, "one").folder(&data);
    fs::write(old.join("config.ini"), "mine").unwrap();
    assert!(matches!(
        prepared(&data, &root),
        Err(Error::Edited(name)) if name == "one"
    ));
    install(&data, &server, &next)
        .map(|_| ())
        .map_err(|error| error.to_string())
        .unwrap();
    prepared(&data, &root).unwrap();
    assert_eq!(fs::read_to_string(old.join("config.ini")).unwrap(), "mine");
}

/// An update finishes when the replaced package cannot be deleted.
#[cfg(unix)]
#[test]
fn an_update_that_cannot_delete_the_replaced_package_still_finishes() {
    let root = Scratch::new("update-shut-package");
    let data = data(&root);
    let server = echo();
    let one = listed(&server, "one", &[("/a1", "one.asi"), ("/c1", "config.ini")]);
    let next = listed(&server, "one", &[("/a2", "one.asi"), ("/c2", "config.ini")]);
    install(&data, &server, &one).unwrap();
    let old = named(&data, "one").folder(&data);
    fs::set_permissions(&old, fs::Permissions::from_mode(0o555)).unwrap();
    let shut = fs::write(old.join("probe"), b"").is_err();
    let updated = install(&data, &server, &next)
        .map(|_| ())
        .map_err(|error| error.to_string());
    let waits = Store::read(data.path()).unwrap().waits(&next, &[]);
    let played = prepared(&data, &root);
    fs::set_permissions(&old, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(shut, "this account ignores permissions");
    assert!(!waits);
    assert!(played.is_ok(), "{played:?}");
    assert_eq!(updated, Ok(()));
}
