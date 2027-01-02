//! The tests of `engine::setup` that need its test doors: a local server without HTTPS and a chosen
//! `python3`. Proton and umu are stood in for by one shell script, packed as umu's release, that
//! leaves a prefix the way Proton does; it runs in the real sandbox.

mod builds;
mod files;
mod mods;
mod recovery;
mod victory;
pub(crate) use files::Key;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{Cursor, Write};
use std::net::SocketAddr;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::digest;
use flate2::Compression;
use flate2::write::GzEncoder;
use lzma_rust2::{XzOptions, XzWriter};
use tar::{EntryType, Header};
use zip::write::SimpleFileOptions;

use super::*;
use crate::engine::test_server::{Server, head, send_file};

/// A folder that goes away with the test, on the disk the build uses.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let program = env::current_exe().expect("this test program");
        let build = program.ancestors().nth(2).expect("the build folder");
        let root = build.join(format!("tmp/setup-{name}-{}", process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).expect("clear the old test folder");
        }
        fs::create_dir_all(&root).expect("make the test folder");
        Self(fs::canonicalize(root).expect("the test folder without links"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(_leftover) = fs::remove_dir_all(&self.0) {}
    }
}

/// One entry of an archive: its name, its content, its mode, or where it links to.
enum Entry {
    File(String, Vec<u8>, u32),
    Link(String, String),
}

fn file(name: &str, content: &[u8], mode: u32) -> Entry {
    Entry::File(name.to_owned(), content.to_vec(), mode)
}

fn tar(entries: &[Entry]) -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    for entry in entries {
        let mut header = Header::new_gnu();
        match entry {
            Entry::File(name, content, mode) => {
                header.set_entry_type(EntryType::Regular);
                header.set_mode(*mode);
                header.set_size(content.len() as u64);
                header.set_cksum();
                archive
                    .append_data(&mut header, name, content.as_slice())
                    .expect("pack a file");
            }
            Entry::Link(name, target) => {
                header.set_entry_type(EntryType::Symlink);
                header.set_mode(0o777);
                header.set_size(0);
                archive
                    .append_link(&mut header, name, target.as_str())
                    .expect("pack a link");
            }
        }
    }
    archive.into_inner().expect("end the archive")
}

fn tar_gz(entries: &[Entry]) -> Vec<u8> {
    let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
    packed.write_all(&tar(entries)).expect("pack");
    packed.finish().expect("end the archive")
}

fn tar_xz(entries: &[Entry]) -> Vec<u8> {
    let mut packed = XzWriter::new(Vec::new(), XzOptions::with_preset(1)).expect("an xz writer");
    packed.write_all(&tar(entries)).expect("pack");
    packed.finish().expect("end the archive")
}

fn zip(entries: &[Entry]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for entry in entries {
        match entry {
            Entry::File(name, content, mode) => {
                let options = SimpleFileOptions::default().unix_permissions(*mode);
                archive
                    .start_file(name.as_str(), options)
                    .expect("start a file");
                archive.write_all(content).expect("pack a file");
            }
            Entry::Link(name, target) => archive
                .add_symlink(name.as_str(), target.as_str(), SimpleFileOptions::default())
                .expect("pack a link"),
        }
    }
    archive.finish().expect("end the archive").into_inner()
}

fn sha256(bytes: &[u8]) -> Sha256 {
    let digest = digest::digest(&digest::SHA256, bytes);
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        .parse()
        .expect("a SHA-256")
}

/// Stands in for umu, Proton and Wine. It writes down how it was called and what it could reach,
/// then leaves a prefix with larp's settings as `reg import` does; `behaviour` in the Proton's
/// folder makes it fail, end without a prefix, or hang.
fn fake_umu(person_home: &Path, tools: &Path) -> Vec<u8> {
    format!(
        r#"#!/bin/sh
calls="${{WINEPREFIX%/*}}/umu-calls"
{{
    printf 'call %s\n' "$*"
    printf 'host %s\n' "$(cat /etc/hostname)"
    printf 'home %s\n' "$HOME"
    printf 'proton %s\n' "$PROTONPATH"
    if [ -e '{home}' ]; then echo 'sees the home'; fi
    if touch "$PROTONPATH/written" 2>/dev/null; then echo 'wrote proton'; fi
    if touch '{tools}/written' 2>/dev/null; then echo 'wrote tools'; fi
}} >> "$calls"
case "$(cat "$PROTONPATH/behaviour" 2>/dev/null)" in
    fail) echo 'wine: could not load kernel32.dll'; echo 'the last line of Proton'; exit 5 ;;
    quiet) exit 0 ;;
    hang) exec sleep 600 ;;
esac
if [ "$1" = winecfg ]; then
    {{
        printf 'window %s\n' "$WAYLAND_DISPLAY"
        if [ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]; then echo 'reaches the session'; fi
        if [ -f "$WINEPREFIX/user.reg" ]; then echo 'finds the prefix'; fi
    }} >> "$calls"
    exit 0
fi
settings=$(printf '%s' "$3" | sed 's/^Z://; s/\\/\//g')
[ "$1 $2" = 'reg import' ] && [ -f "$settings" ] || exit 7
mkdir -p "$WINEPREFIX/drive_c/windows/system32" || exit 6
[ -e "$WINEPREFIX/pfx" ] || ln -s . "$WINEPREFIX/pfx"
compiler="$WINEPREFIX/drive_c/windows/system32/d3dcompiler_47.dll"
[ -e "$compiler" ] || ln -s "$PROTONPATH/files/d3dcompiler_47.dll" "$compiler"
if ! grep -q larp.exe "$WINEPREFIX/user.reg" 2>/dev/null; then
    cat >> "$WINEPREFIX/user.reg" <<'REG'
WINE REGISTRY Version 2

[Software\\Wine\\AppDefaults\\larp.exe] 1797178870
#time=1dd8b1df6fc8c20
"Version"="win11"

[Software\\Wine\\DllOverrides] 1797178870
"d3dcompiler_47"="native"
REG
fi
"#,
        home = person_home.display(),
        tools = tools.display(),
    )
    .into_bytes()
}

const COMPILER: &[u8] = b"Microsoft's shader compiler";
const BUILTIN: &[u8] = b"Wine's own shader compiler";
const MANIFEST: &[u8] = b"\"manifest\"\n{\n  \"require_tool_appid\" \"4183110\"\n}\n";

fn proton_entries(version: &str) -> Vec<Entry> {
    vec![
        file(
            &format!("{version}/proton"),
            b"#!/usr/bin/env python3\n",
            0o755,
        ),
        file(&format!("{version}/toolmanifest.vdf"), MANIFEST, 0o644),
        file(
            &format!("{version}/files/d3dcompiler_47.dll"),
            BUILTIN,
            0o644,
        ),
    ]
}

/// Every file of a fixture's packages, served by path, with the packages that name them.
struct Fixture {
    scratch: Scratch,
    data: PathBuf,
    home: PathBuf,
    served: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    /// Paths whose whole file is sent only in half, and then nothing for a minute.
    stalled: Arc<Mutex<Vec<String>>>,
    server: Server,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let scratch = Scratch::new(name);
        let data = scratch.0.join("data");
        let home = scratch.0.join("home");
        fs::create_dir_all(home.join(".config/sixstar")).expect("make the home");
        // Empty, as the launcher's state leaves a new data folder.
        fs::create_dir_all(&data).expect("make the data folder");
        let served = Arc::new(Mutex::new(BTreeMap::<String, Vec<u8>>::new()));
        let stalled = Arc::new(Mutex::new(Vec::<String>::new()));
        let files = Arc::clone(&served);
        let stalls = Arc::clone(&stalled);
        let server = Server::start(move |_, request, stream| {
            let file = files
                .lock()
                .expect("the served files")
                .get(&request.path)
                .cloned();
            let stall = stalls
                .lock()
                .expect("the stalled paths")
                .contains(&request.path);
            match file {
                Some(file) if stall && request.from.is_none() => {
                    send_file(stream, request, &file, "\"v1\"", Some(file.len() / 2))?;
                    thread::sleep(Duration::from_secs(60));
                    Ok(())
                }
                Some(file) => send_file(stream, request, &file, "\"v1\"", None),
                None => head(stream, "404 Not Found", "Content-Length: 0\r\n"),
            }
        });
        Self {
            scratch,
            data,
            home,
            served,
            stalled,
            server,
        }
    }

    fn requests_for(&self, path: &str) -> Vec<Option<usize>> {
        self.server
            .requests()
            .into_iter()
            .filter(|request| request.path == path)
            .map(|request| request.from)
            .collect()
    }

    fn mark(&self) -> String {
        fs::read_to_string(self.data.join("game/prefix/.sixstar-made")).expect("the prefix's mark")
    }

    fn tools(&self) -> Tools {
        Tools::find(&self.data).expect("the tools folder")
    }

    fn host(&self) -> Host {
        Host {
            person_home: self.home.clone(),
            config: self.home.join(".config/sixstar"),
        }
    }

    fn conduct(&self) -> Conduct {
        Conduct {
            fetch: fetch::Conduct::through(self.server.door),
            python: python::FOLDERS.iter().map(PathBuf::from).collect(),
        }
    }

    /// A package served from here.
    fn package(&self, name: &str, version: &str, kind: Kind, file: Vec<u8>) -> Package {
        let path = format!("/{name}-{version}");
        let package = Package {
            name: name.to_owned(),
            version: version.to_owned(),
            addresses: vec![self.server.address(&path[1..])],
            size: file.len() as u64,
            sha256: sha256(&file),
            kind,
            unpacked_size: 1 << 20,
        };
        self.served
            .lock()
            .expect("the served files")
            .insert(path, file);
        package
    }

    fn proton(&self, version: &str) -> Package {
        self.package(
            "proton",
            version,
            Kind::TarGz,
            tar_gz(&proton_entries(version)),
        )
    }

    fn larp(&self, version: &str) -> Package {
        self.larp_carrying(version, Vec::new())
    }

    /// larp's release with `more` beside what every release of the fixture holds.
    fn larp_carrying(&self, version: &str, more: Vec<Entry>) -> Package {
        let mut entries = vec![
            file("Larp/options.ini", b"[larp]\n", 0o644),
            file(
                "Larp/bin/larp.exe",
                format!("larp {version}").as_bytes(),
                0o755,
            ),
            file("Larp/bin/D3D12/D3D12Core.dll", b"shadows vkd3d", 0o644),
            file("Larp/bin/shader-replace/a.dxil", b"shader", 0o644),
        ];
        entries.extend(more);
        self.package("larp", version, Kind::Zip, zip(&entries))
    }

    /// Everything from these hosts, with a downloaded Proton.
    fn files(&self) -> Files {
        Files {
            larp: self.larp("v1"),
            build: None,
            proton: Proton::Download(self.proton("GE-Proton1")),
            umu: self.package(
                "umu",
                "1.4.4",
                Kind::Tar,
                tar(&[file(
                    "umu/umu-run",
                    &fake_umu(&self.home, &self.data.join("tools")),
                    0o755,
                )]),
            ),
            sdl3: self.package(
                "sdl3",
                "3.4.22",
                Kind::Zip,
                zip(&[file("SDL3.dll", b"controllers", 0o644)]),
            ),
            shader_compiler: self.package(
                "d3dcompiler",
                "47",
                Kind::File {
                    name: "d3dcompiler_47.dll".to_owned(),
                },
                COMPILER.to_vec(),
            ),
            runtime: self.package(
                "runtime",
                "4.0",
                Kind::TarXz,
                tar_xz(&[
                    file("SteamLinuxRuntime_4/_v2-entry-point", b"#!/bin/sh\n", 0o755),
                    file(
                        "SteamLinuxRuntime_4/steamrt4_platform_4.0/files/lib",
                        b"library",
                        0o644,
                    ),
                    Entry::Link(
                        "SteamLinuxRuntime_4/run".to_owned(),
                        "_v2-entry-point".to_owned(),
                    ),
                ]),
            ),
            overrides: crate::engine::list::Overrides::strict(),
        }
    }

    /// A Proton the person installed, outside the data folder.
    fn installed_proton(&self, behaviour: &str) -> PathBuf {
        let folder = self.scratch.0.join("installed/GE-Proton9-1");
        fs::create_dir_all(folder.join("files")).expect("make the Proton");
        fs::write(folder.join("proton"), "#!/usr/bin/env python3\n").expect("write proton");
        fs::write(folder.join("toolmanifest.vdf"), MANIFEST).expect("write the manifest");
        fs::write(folder.join("files/d3dcompiler_47.dll"), BUILTIN).expect("write the dll");
        fs::write(folder.join("behaviour"), behaviour).expect("write the behaviour");
        folder
    }

    fn prepare(&self, files: &Files, events: &mut Vec<Event>) -> Result<Ready, SetupError> {
        prepare_with(
            &self.conduct(),
            &Tools::find(&self.data)?,
            files,
            &self.host(),
            &Cancel::default(),
            &mut |event| events.push(event),
        )
    }

    /// What the stand-in for umu wrote down, one line per fact.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.data.join("game/umu-calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

/// An address on which nothing answers: a port below 1024 is never handed out for port 0, so no
/// server of the tests can take it.
fn closed_door() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 1))
}

/// Every entry below a folder with its kind, size, modification time and where links lead.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, String> {
    fn walk(root: &Path, folder: &Path, found: &mut BTreeMap<PathBuf, String>) {
        for entry in fs::read_dir(folder).expect("list a folder") {
            let path = entry.expect("an entry").path();
            let metadata = fs::symlink_metadata(&path).expect("look at an entry");
            let what = if metadata.is_symlink() {
                format!("link {}", fs::read_link(&path).expect("a link").display())
            } else {
                format!(
                    "{:o} {} {}.{}",
                    metadata.permissions().mode(),
                    metadata.len(),
                    metadata.mtime(),
                    metadata.mtime_nsec()
                )
            };
            if metadata.is_dir() {
                walk(root, &path, found);
            }
            found.insert(path.strip_prefix(root).expect("below").to_owned(), what);
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

/// Every entry below a folder: a folder, a file with its content, or where a link leads.
fn kinds(root: &Path) -> BTreeMap<String, String> {
    snapshot(root)
        .into_keys()
        .map(|name| {
            let path = root.join(&name);
            let metadata = fs::symlink_metadata(&path).expect("look at an entry");
            let what = if metadata.is_symlink() {
                format!("link {}", fs::read_link(&path).expect("a link").display())
            } else if metadata.is_dir() {
                "folder".to_owned()
            } else {
                format!(
                    "file {}",
                    String::from_utf8_lossy(&fs::read(&path).expect("a file"))
                )
            };
            (name.display().to_string(), what)
        })
        .collect()
}

fn parts_done(events: &[Event]) -> Vec<Part> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Done { part } => Some(*part),
            _ => None,
        })
        .collect()
}

#[test]
fn from_nothing_everything_is_brought_reported_and_prepared_in_the_sandbox() {
    let fixture = Fixture::new("nothing");
    let files = fixture.files();
    let mut events = Vec::new();
    let ready = fixture.prepare(&files, &mut events).expect("the setup");

    let Proton::Download(proton) = &files.proton else {
        unreachable!("the fixture downloads its Proton")
    };
    let planned = |part, package: &Package| Planned {
        part,
        version: package.version.clone(),
        is_here: false,
        download: package.size,
        size: package.size,
    };
    let windows_folder = Planned {
        part: Part::WindowsFolder,
        version: String::new(),
        is_here: false,
        download: 0,
        size: 0,
    };
    assert_eq!(
        events.first(),
        Some(&Event::Plan(vec![
            planned(Part::Larp, &files.larp),
            planned(Part::Proton, proton),
            planned(Part::Umu, &files.umu),
            planned(Part::ControllerSupport, &files.sdl3),
            planned(Part::ShaderCompiler, &files.shader_compiler),
            planned(Part::ProtonRuntime, &files.runtime),
            windows_folder,
        ]))
    );
    for (part, package) in [
        (Part::Larp, &files.larp),
        (Part::Proton, proton),
        (Part::Umu, &files.umu),
        (Part::ControllerSupport, &files.sdl3),
        (Part::ShaderCompiler, &files.shader_compiler),
        (Part::ProtonRuntime, &files.runtime),
    ] {
        let last = Event::Fetching {
            part,
            progress: Progress {
                step: Step::Downloading,
                done: package.size,
                total: package.size,
            },
        };
        assert!(events.contains(&last), "{part:?}: {events:?}");
        assert!(
            fetch::is_complete(&fixture.data, package),
            "{part:?} is not in place"
        );
    }
    assert_eq!(
        parts_done(&events),
        [
            Part::Proton,
            Part::Larp,
            Part::Umu,
            Part::ControllerSupport,
            Part::ShaderCompiler,
            Part::ProtonRuntime,
            Part::WindowsFolder
        ]
    );
    assert!(events.contains(&Event::Preparing {
        part: Part::WindowsFolder
    }));

    // larp's folder: links into the release, `SDL3.dll` beside `larp.exe`, no `D3D12`.
    let tools = fixture.data.join("tools");
    let release = tools.join("larp/v1/files/Larp");
    let larp = tools.join(".setup/larp/v1+3.4.22");
    assert_eq!(ready.larp_exe, larp.join("bin/larp.exe"));
    let link = |target: PathBuf| format!("link {}", target.display());
    assert_eq!(
        kinds(&larp),
        BTreeMap::from([
            ("bin".to_owned(), "folder".to_owned()),
            (
                "bin/SDL3.dll".to_owned(),
                link(tools.join("sdl3/3.4.22/files/SDL3.dll"))
            ),
            (
                "bin/larp.exe".to_owned(),
                link(release.join("bin/larp.exe"))
            ),
            (
                "bin/shader-replace".to_owned(),
                link(release.join("bin/shader-replace"))
            ),
            ("options.ini".to_owned(), link(release.join("options.ini"))),
        ])
    );
    assert_eq!(fs::read(&ready.larp_exe).expect("read larp"), b"larp v1");

    // umu's runtime: a writable copy with umu's link and the mark of a finished setup.
    let placed = fixture.data.join("game/umu/umu/steamrt4");
    assert_eq!(
        fs::read_link(placed.join("umu")).expect("umu's link"),
        Path::new("_v2-entry-point")
    );
    assert_eq!(
        fs::read(placed.join(".installed.ok")).expect("the mark"),
        b"ok\n"
    );
    assert_eq!(
        fs::read(placed.join("steamrt4_platform_4.0/files/lib")).expect("a runtime file"),
        b"library"
    );

    // The prefix: Proton's settings, Microsoft's DLL in place of Proton's link, Proton unchanged.
    let prefix = fixture.data.join("game/prefix");
    let registry = fs::read_to_string(prefix.join("user.reg")).expect("the registry");
    assert!(prefix::holds_settings(&registry), "{registry}");
    let compiler = prefix.join("drive_c/windows/system32/d3dcompiler_47.dll");
    assert!(
        !fs::symlink_metadata(&compiler)
            .expect("the dll")
            .is_symlink(),
        "the prefix still links into Proton's folder"
    );
    assert_eq!(fs::read(&compiler).expect("read the dll"), COMPILER);
    assert_eq!(
        fs::read(ready.proton.join("files/d3dcompiler_47.dll")).expect("Proton's dll"),
        BUILTIN
    );

    // The one program that ran was in the sandbox and could write neither Proton nor the tools.
    let calls = fixture.calls();
    let settings = prefix::windows_path(&tools.join(".setup/prefix.reg")).expect("Unicode");
    assert_eq!(
        calls,
        [
            format!("call reg import {}", settings.to_string_lossy()),
            "host sandbox".to_owned(),
            format!("home {}", fixture.data.join("game/home").display()),
            format!("proton {}", ready.proton.display()),
        ]
    );
    assert_eq!(
        ready,
        Ready {
            game: fixture.data.join("game"),
            read_only: vec![tools.clone()],
            larp_exe: larp.join("bin/larp.exe"),
            proton: tools.join("proton/GE-Proton1/files/GE-Proton1"),
            umu_run: tools.join("umu/1.4.4/files/umu/umu-run"),
            umu_folders: fixture.data.join("game/umu"),
            prefix,
            saves: fixture.data.join("game/data"),
            caches: fixture.data.join("game/cache/larp"),
            tools: fixture.tools(),
        }
    );
}

/// A version's record as Windows writes it: an OS name is `{"Windows":[utf16 units]}`, which this
/// system refuses to read.
fn windows_record(entries: &[(&str, u64)]) -> String {
    let sha = "ab".repeat(32);
    let entries: Vec<String> = entries
        .iter()
        .map(|(name, size)| {
            let units: Vec<u16> = name.encode_utf16().collect();
            format!(
                r#"[{{"Windows":{units:?}}},{{"File":{{"size":{size},"sha256":"{sha}","executable":true}}}}]"#
            )
        })
        .collect();
    format!(
        r#"{{"sha256":"{sha}","kind":"Zip","entries":[{}]}}"#,
        entries.join(",")
    )
}

/// A data folder that Windows also uses keeps Windows' packages and larp folder: Linux brings its
/// own `larp` and `sdl3` and touches neither, and the next start asks for nothing.
#[test]
fn a_data_folder_used_by_windows_too_keeps_windows_packages_and_larp_folder() {
    let fixture = Fixture::new("shared-with-windows");
    let files = fixture.files();
    for (folder, name, data) in [
        (
            "tools/larp-windows/v1",
            "Larp\\bin\\larp.exe",
            b"windows larp".as_slice(),
        ),
        (
            "tools/sdl3-windows/3.4.22",
            "SDL3.dll",
            b"windows sdl3".as_slice(),
        ),
    ] {
        let package = fixture.data.join(folder);
        let file = package.join("files").join(name);
        fs::create_dir_all(file.parent().expect("a folder")).expect("make the folder");
        fs::write(&file, data).expect("write the file");
        fs::write(
            package.join("record.json"),
            windows_record(&[(name, data.len() as u64)]),
        )
        .expect("write the record");
    }
    let windows_folder = fixture
        .data
        .join("tools/.setup/larp/v1+3.4.22+0123456789abcdef+fedcba9876543210");
    fs::create_dir_all(windows_folder.join("bin")).expect("make the folder");
    fs::write(windows_folder.join("bin/larp.exe"), b"windows prepared").expect("write it");
    let before = snapshot(&fixture.data);
    let owned = |path: &Path| {
        path.starts_with(fixture.data.join("tools/larp-windows"))
            || path.starts_with(fixture.data.join("tools/sdl3-windows"))
            || path.starts_with(&windows_folder)
    };
    let unchanged = |fixture: &Fixture| {
        let after = snapshot(&fixture.data);
        let kept: Vec<_> = after
            .keys()
            .filter_map(|path| path.file_name()?.to_str())
            .filter(|name| name.starts_with(".kept-"))
            .collect();
        assert!(kept.is_empty(), "a folder was set aside: {kept:?}");
        for (path, what) in before.iter().filter(|(path, _)| owned(path)) {
            assert_eq!(after.get(path), Some(what), "{} changed", path.display());
        }
    };

    let ready = fixture
        .prepare(&files, &mut Vec::new())
        .expect("the Linux setup");
    assert_eq!(
        ready.larp_exe,
        fixture
            .data
            .join("tools/.setup/larp/v1+3.4.22/bin/larp.exe")
    );
    assert!(
        fixture
            .data
            .join("tools/larp/v1/files/Larp/bin/larp.exe")
            .is_file()
    );
    assert!(
        fixture
            .data
            .join("tools/sdl3/3.4.22/files/SDL3.dll")
            .is_file()
    );
    unchanged(&fixture);

    let requests = fixture.server.requests().len();
    let again = fixture
        .prepare(&files, &mut Vec::new())
        .expect("the next Linux setup");
    assert_eq!(again, ready);
    assert_eq!(fixture.server.requests().len(), requests, "asked for more");
    unchanged(&fixture);
}

#[test]
fn a_finished_setup_changes_nothing_needs_no_network_and_takes_under_a_second() {
    let mut fixture = Fixture::new("twice");
    let files = fixture.files();
    let first = fixture.prepare(&files, &mut Vec::new()).expect("the setup");
    let before = snapshot(&fixture.data);
    fixture.server = Server::start(|_, _, _| Ok(()));
    let offline = Conduct {
        fetch: fetch::Conduct::through(closed_door()),
        ..fixture.conduct()
    };
    let started = Instant::now();
    let mut events = Vec::new();
    let second = prepare_with(
        &offline,
        &fixture.tools(),
        &files,
        &fixture.host(),
        &Cancel::default(),
        &mut |event| events.push(event),
    )
    .expect("the second setup");
    let took = started.elapsed();
    assert!(took < Duration::from_secs(1), "{took:?}");
    assert_eq!(second, first);
    assert_eq!(snapshot(&fixture.data), before);
    assert_eq!(fixture.calls().len(), 4, "Proton ran again");
    let Some(Event::Plan(plan)) = events.first() else {
        panic!("no plan first: {events:?}")
    };
    assert_eq!(
        plan.iter()
            .map(|planned| planned.download)
            .collect::<Vec<_>>(),
        [0; 7]
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Preparing { .. })),
        "{events:?}"
    );
}

/// The release's `bin/dlss` comes into larp's folder as a link, as the rest of its `bin/` does,
/// beside no file of the driver's and no folder in the home; a second setup changes nothing and
/// needs no network.
#[test]
fn a_release_s_dlss_is_linked_with_the_rest_and_nothing_else_is_made() {
    let mut fixture = Fixture::new("dlss");
    let mut files = fixture.files();
    files.larp = fixture.larp_carrying(
        "v1",
        vec![
            file("Larp/bin/dlss/nvngx_dlss.dll", b"upscaler", 0o644),
            file("Larp/bin/dlss/nvngx_dlssd.dll", b"denoiser", 0o644),
            file("Larp/bin/dlss/nvngx_dlssg.dll", b"frames", 0o644),
        ],
    );
    // Where larp's own script keeps a person's DLSS: the setup leaves it as it is.
    let own = fixture.home.join(".local/share/larp/dlss");
    fs::create_dir_all(&own).expect("make the person's folder");
    fs::write(own.join("nvngx_dlss.dll"), b"the person's").expect("write the person's DLL");
    let home = snapshot(&fixture.home);

    let ready = fixture.prepare(&files, &mut Vec::new()).expect("the setup");
    let tools = fixture.data.join("tools");
    let release = tools.join("larp/v1/files/Larp");
    let larp = tools.join(".setup/larp/v1+3.4.22");
    let link = |target: PathBuf| format!("link {}", target.display());
    assert_eq!(
        kinds(&larp),
        BTreeMap::from([
            ("bin".to_owned(), "folder".to_owned()),
            (
                "bin/SDL3.dll".to_owned(),
                link(tools.join("sdl3/3.4.22/files/SDL3.dll"))
            ),
            ("bin/dlss".to_owned(), link(release.join("bin/dlss"))),
            (
                "bin/larp.exe".to_owned(),
                link(release.join("bin/larp.exe"))
            ),
            (
                "bin/shader-replace".to_owned(),
                link(release.join("bin/shader-replace"))
            ),
            ("options.ini".to_owned(), link(release.join("options.ini"))),
        ])
    );
    assert_eq!(
        fs::read(larp.join("bin/dlss/nvngx_dlss.dll")).expect("read DLSS through the link"),
        b"upscaler"
    );
    assert_eq!(snapshot(&fixture.home), home);

    let before = snapshot(&fixture.data);
    fixture.server = Server::start(|_, _, _| Ok(()));
    let offline = Conduct {
        fetch: fetch::Conduct::through(closed_door()),
        ..fixture.conduct()
    };
    let second = prepare_with(
        &offline,
        &fixture.tools(),
        &files,
        &fixture.host(),
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the second setup");
    assert_eq!(second, ready);
    assert_eq!(snapshot(&fixture.data), before);
    assert_eq!(snapshot(&fixture.home), home);
}

/// Runs a setup on a thread of its own and cancels it once `when` is reported. Gives the result
/// and how long it took after the cancel.
fn cancel_when(
    fixture: &Fixture,
    files: &Files,
    when: impl Fn(&Event) -> bool,
) -> (Result<Ready, SetupError>, Duration) {
    let cancel = Cancel::default();
    let (sender, events) = std::sync::mpsc::channel();
    let (conduct, tools, host, files, inner) = (
        fixture.conduct(),
        fixture.tools(),
        fixture.host(),
        files.clone(),
        cancel.clone(),
    );
    let setup = thread::spawn(move || {
        prepare_with(&conduct, &tools, &files, &host, &inner, &mut |event| {
            drop(sender.send(event));
        })
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let event = events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("the awaited report");
        if when(&event) {
            break;
        }
    }
    // The sandbox stands within this.
    thread::sleep(Duration::from_millis(300));
    let cancelled = Instant::now();
    cancel.cancel();
    let result = setup.join().expect("the setup's thread");
    (result, cancelled.elapsed())
}

#[test]
fn a_cancel_ends_a_download_within_a_second_and_the_next_call_goes_on_from_there() {
    let fixture = Fixture::new("cancel-download");
    let files = fixture.files();
    let proton_path = "/proton-GE-Proton1".to_owned();
    fixture
        .stalled
        .lock()
        .expect("the stalled paths")
        .push(proton_path.clone());
    let (result, took) = cancel_when(
        &fixture,
        &files,
        |event| matches!(event, Event::Fetching { part: Part::Proton, progress } if progress.done > 0),
    );
    assert!(matches!(result, Err(SetupError::Cancelled)), "{result:?}");
    assert!(took < Duration::from_secs(1), "{took:?}");

    let Proton::Download(proton) = &files.proton else {
        unreachable!("the fixture downloads its Proton")
    };
    let work = fixture.data.join("tools/proton/.GE-Proton1.work");
    let kept = fs::metadata(work.join("download"))
        .expect("the kept download")
        .len();
    let half = usize::try_from(proton.size / 2).expect("a small file");
    assert_eq!(kept, half as u64, "the stalled download's bytes");
    assert_eq!(fetch::have(&fixture.data, proton), kept);
    let rest = files.umu.size + files.sdl3.size + files.shader_compiler.size + files.runtime.size;
    assert_eq!(
        still_to_download(&fixture.data, &files),
        proton.size - kept + rest
    );
    assert_eq!(
        space_needed(&fixture.data, &files),
        proton.size - kept
            + rest
            + proton.unpacked_size
            + files.umu.unpacked_size
            + files.sdl3.unpacked_size
            + files.shader_compiler.unpacked_size
            + files.runtime.unpacked_size
    );

    fixture.stalled.lock().expect("the stalled paths").clear();
    let mut events = Vec::new();
    fixture
        .prepare(&files, &mut events)
        .expect("the next setup");
    let Some(Event::Plan(plan)) = events.first() else {
        panic!("no plan: {events:?}")
    };
    let planned = plan
        .iter()
        .find(|planned| planned.part == Part::Proton)
        .expect("Proton's part");
    assert_eq!(planned.size, proton.size);
    assert_eq!(
        planned.download,
        proton.size - kept,
        "the plan counts the kept bytes"
    );
    let larp = plan
        .iter()
        .find(|planned| planned.part == Part::Larp)
        .expect("larp's part");
    assert_eq!(larp.download, 0, "larp was brought whole");
    assert_eq!(fixture.requests_for(&proton_path), [None, Some(half)]);
}

/// A kept download whose source is not the file the setup wants counts as nothing: the plan asks
/// for the whole package, and the fetch starts the file over.
#[test]
fn a_kept_download_the_fetch_throws_away_counts_as_nothing() {
    let fixture = Fixture::new("discarded-download");
    let files = fixture.files();
    let proton_path = "/proton-GE-Proton1".to_owned();
    fixture
        .stalled
        .lock()
        .expect("the stalled paths")
        .push(proton_path.clone());
    let (result, _) = cancel_when(
        &fixture,
        &files,
        |event| matches!(event, Event::Fetching { part: Part::Proton, progress } if progress.done > 0),
    );
    assert!(matches!(result, Err(SetupError::Cancelled)), "{result:?}");
    let Proton::Download(proton) = &files.proton else {
        unreachable!("the fixture downloads its Proton")
    };
    let work = fixture.data.join("tools/proton/.GE-Proton1.work");
    let kept = fs::metadata(work.join("download"))
        .expect("the kept download")
        .len();
    assert!(kept > 0, "nothing was kept");
    let source = work.join("source.json");
    let mut other: serde_json::Value =
        serde_json::from_slice(&fs::read(&source).expect("the source")).expect("a source");
    other["size"] = serde_json::json!(proton.size + 1);
    fs::write(&source, serde_json::to_vec(&other).expect("the source")).expect("write the source");
    assert_eq!(
        fetch::have(&fixture.data, proton),
        0,
        "the fetch throws the kept file away"
    );

    fixture.stalled.lock().expect("the stalled paths").clear();
    let mut events = Vec::new();
    fixture.prepare(&files, &mut events).expect("the setup");
    let Some(Event::Plan(plan)) = events.first() else {
        panic!("no plan: {events:?}")
    };
    let planned = plan
        .iter()
        .find(|planned| planned.part == Part::Proton)
        .expect("Proton's part");
    assert_eq!(
        planned.download, proton.size,
        "the thrown-away bytes counted in the plan"
    );
    assert_eq!(
        fixture.requests_for(&proton_path),
        [None, None],
        "the fetch started the file over"
    );
}

#[test]
fn a_cancel_ends_the_making_of_the_prefix_within_a_second_and_the_next_call_makes_it() {
    let fixture = Fixture::new("cancel-prefix");
    let mut files = fixture.files();
    let installed = fixture.installed_proton("hang");
    files.proton = Proton::Installed(installed.clone());
    let (result, took) = cancel_when(&fixture, &files, |event| {
        *event
            == Event::Preparing {
                part: Part::WindowsFolder,
            }
    });
    assert!(matches!(result, Err(SetupError::Cancelled)), "{result:?}");
    assert!(took < Duration::from_secs(1), "{took:?}");

    fs::write(installed.join("behaviour"), "").expect("let the Proton work");
    fixture
        .prepare(&files, &mut Vec::new())
        .expect("the next setup");
    assert_eq!(fixture.mark(), installed.display().to_string());
}

#[test]
fn a_new_proton_and_larp_lie_beside_the_old_ones_the_saves_stay_and_going_back_works() {
    let mut fixture = Fixture::new("versions");
    let old = fixture.files();
    let first = fixture
        .prepare(&old, &mut Vec::new())
        .expect("the first setup");
    let folder = first.saves.join("0000A1B2/saves");
    fs::create_dir_all(&folder).expect("the title's saves");
    let save = folder.join("save-1");
    fs::write(&save, "a save").expect("write a save");

    let new = Files {
        larp: fixture.larp("v2"),
        proton: Proton::Download(fixture.proton("GE-Proton2")),
        ..old.clone()
    };
    let second = fixture
        .prepare(&new, &mut Vec::new())
        .expect("the second setup");
    let tools = fixture.data.join("tools");
    for kept in [
        "proton/GE-Proton1/files/GE-Proton1/proton",
        "proton/GE-Proton2/files/GE-Proton2/proton",
        ".setup/larp/v1+3.4.22/bin/larp.exe",
        ".setup/larp/v2+3.4.22/bin/larp.exe",
    ] {
        assert!(tools.join(kept).is_file(), "{kept} is gone");
    }
    assert_eq!(fs::read(&second.larp_exe).expect("read larp"), b"larp v2");
    assert_eq!(fixture.mark(), second.proton.display().to_string());
    assert_eq!(fs::read_to_string(&save).expect("the save"), "a save");
    assert_eq!(fixture.calls().len(), 8, "Proton did not update the prefix");

    fixture.server = Server::start(|_, _, _| Ok(()));
    let back = prepare_with(
        &Conduct {
            fetch: fetch::Conduct::through(closed_door()),
            ..fixture.conduct()
        },
        &fixture.tools(),
        &old,
        &fixture.host(),
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("going back without network");
    assert_eq!(back, first);
    assert_eq!(fixture.mark(), first.proton.display().to_string());
    assert_eq!(fs::read_to_string(&save).expect("the save"), "a save");
    assert_eq!(
        fixture.calls().len(),
        12,
        "Proton did not update the prefix"
    );
}

/// C3-k: winecfg runs through umu on the game's prefix, in a sandbox that shows its window on the
/// session and keeps the person's home and the tools out of its reach.
#[test]
fn winecfg_opens_on_the_game_prefix_in_the_sandbox_with_the_session() {
    let fixture = Fixture::new("winecfg");
    let files = fixture.files();
    fixture.prepare(&files, &mut Vec::new()).expect("the setup");
    let before = fixture.calls().len();
    // A socket's path has to be short: the build's folder for tests is too deep for one.
    let session = tempfile::Builder::new()
        .prefix("session-")
        .tempdir()
        .expect("make the session's folder");
    let wayland = session.path().join("wayland-0");
    let listener = std::os::unix::net::UnixListener::bind(&wayland).expect("listen");
    std::thread::spawn(move || while listener.accept().is_ok() {});

    winecfg_with(
        &fixture.conduct(),
        &fixture.tools(),
        &files,
        &fixture.host(),
        Some(&wayland),
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("winecfg");
    let calls = fixture.calls();
    let winecfg = &calls[before..];
    assert_eq!(winecfg.first().map(String::as_str), Some("call winecfg"));
    for fact in [
        "window wayland-0",
        "reaches the session",
        "finds the prefix",
    ] {
        assert!(
            winecfg.iter().any(|call| call == fact),
            "{fact}: {winecfg:?}"
        );
    }
    for leak in ["sees the home", "wrote proton", "wrote tools"] {
        assert!(
            !winecfg.iter().any(|call| call == leak),
            "{leak}: {winecfg:?}"
        );
    }
    assert!(fixture.data.join("logs/sixstar-winecfg.log").exists());
}

/// C3-k: with the sandbox off, winecfg runs without the sandbox and needs no Wayland session.
#[test]
fn winecfg_without_the_sandbox_uses_the_launchers_own_home() {
    let fixture = Fixture::new("winecfg-plain");
    let files = fixture.files();
    fixture.prepare(&files, &mut Vec::new()).expect("the setup");
    let before = fixture.calls().len();

    winecfg_with(
        &fixture.conduct(),
        &fixture.tools(),
        &files,
        &fixture.host(),
        None,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("winecfg");
    let calls = fixture.calls();
    let winecfg = &calls[before..];
    assert_eq!(winecfg.first().map(String::as_str), Some("call winecfg"));
    let home = format!("home {}", env::var("HOME").unwrap_or_default());
    assert!(
        winecfg.contains(&home),
        "the launcher's own home: {winecfg:?}"
    );
    assert!(
        winecfg.iter().any(|call| call == "finds the prefix"),
        "{winecfg:?}"
    );
    assert!(fixture.data.join("logs/sixstar-winecfg.log").exists());
}

#[test]
fn a_reset_makes_the_prefix_anew_and_keeps_saves_settings_and_shader_caches() {
    let fixture = Fixture::new("reset");
    let files = fixture.files();
    let ready = fixture.prepare(&files, &mut Vec::new()).expect("the setup");
    let junk = ready.prefix.join("drive_c/junk");
    fs::write(&junk, "left by the game").expect("write into the prefix");
    let title = ready.saves.join("0000A1B2");
    fs::create_dir_all(title.join("saves")).expect("the title's saves");
    let kept_files = [
        title.join("saves/save-1"),
        title.join("settings.ini"),
        ready.caches.join("pipelines.bin"),
    ];
    for file in &kept_files {
        fs::write(file, file.display().to_string()).expect("write a kept file");
    }

    let reset = reset_with(
        &fixture.conduct(),
        &fixture.tools(),
        &files,
        &fixture.host(),
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the reset");
    assert_eq!(
        reset,
        Reset {
            kept: vec![
                (Kept::Saves, ready.saves.clone()),
                (Kept::GameSettings, ready.saves.clone()),
                (Kept::ShaderCaches, ready.caches.clone()),
            ],
            ready,
        }
    );
    assert!(!junk.exists(), "the old prefix is still there");
    for file in &kept_files {
        assert_eq!(
            fs::read_to_string(file).expect("a kept file"),
            file.display().to_string()
        );
    }
    assert_eq!(fixture.calls().len(), 8, "Proton did not make the prefix");
}

#[test]
fn without_any_connection_the_setup_says_so_with_what_is_left_to_download() {
    let fixture = Fixture::new("offline");
    let mut files = fixture.files();
    let door = closed_door();
    let mut total = 0;
    let Proton::Download(proton) = &mut files.proton else {
        unreachable!("the fixture downloads its Proton")
    };
    for package in [
        &mut files.larp,
        proton,
        &mut files.umu,
        &mut files.sdl3,
        &mut files.shader_compiler,
        &mut files.runtime,
    ] {
        package.addresses = vec![format!("http://{door}/{}", package.name)];
        total += package.size;
    }
    let conduct = Conduct {
        fetch: fetch::Conduct::through(door),
        ..fixture.conduct()
    };
    let result = prepare_with(
        &conduct,
        &fixture.tools(),
        &files,
        &fixture.host(),
        &Cancel::default(),
        &mut |_| {},
    );
    let Err(SetupError::Offline { missing, source }) = result else {
        panic!("{result:?}")
    };
    assert_eq!(missing, total);
    assert!(
        matches!(source, FetchError::NoConnection { .. }),
        "{source:?}"
    );
}

#[test]
fn a_full_disk_and_a_file_unlike_the_list_have_reasons_of_their_own() {
    let fixture = Fixture::new("refused");
    let mut files = fixture.files();
    files.larp.unpacked_size = u64::MAX / 4;
    let result = fixture.prepare(&files, &mut Vec::new());
    let Err(SetupError::Fetch {
        part: Part::Larp,
        version,
        source: FetchError::NoSpace { missing, .. },
    }) = result
    else {
        panic!("{result:?}")
    };
    assert_eq!(version, "v1");
    assert!(missing > u64::MAX / 8, "{missing}");

    let files = fixture.files();
    let path = "/larp-v1".to_owned();
    let mut served = fixture.served.lock().expect("the served files");
    let file = served.get_mut(&path).expect("larp's file");
    let last = file.len() - 1;
    file[last] ^= 0xff;
    drop(served);
    let result = fixture.prepare(&files, &mut Vec::new());
    assert!(
        matches!(
            result,
            Err(SetupError::Fetch {
                part: Part::Larp,
                source: FetchError::WrongSha256 { .. },
                ..
            })
        ),
        "{result:?}"
    );
}

#[test]
fn a_proton_that_does_not_run_here_is_named_with_its_last_lines() {
    for (behaviour, status, last_lines) in [
        (
            "fail",
            Some(5),
            vec![
                "wine: could not load kernel32.dll".to_owned(),
                "the last line of Proton".to_owned(),
            ],
        ),
        ("quiet", None, Vec::new()),
    ] {
        let fixture = Fixture::new(&format!("proton-{behaviour}"));
        let mut files = fixture.files();
        files.proton = Proton::Installed(fixture.installed_proton(behaviour));
        let result = fixture.prepare(&files, &mut Vec::new());
        let Err(SetupError::ProtonFailed {
            log,
            status: found_status,
            last_lines: found_lines,
        }) = result
        else {
            panic!("{behaviour}: {result:?}")
        };
        assert_eq!(
            log,
            fixture.data.join("logs/sixstar-setup.log"),
            "{behaviour}"
        );
        assert_eq!(found_status, status, "{behaviour}");
        assert_eq!(found_lines, last_lines, "{behaviour}");
        assert!(
            !fixture.data.join("game/prefix/.sixstar-made").exists(),
            "{behaviour}: a prefix Proton did not finish is marked finished"
        );
    }
}

#[test]
fn an_installed_proton_is_used_read_only_where_it_lies() {
    let fixture = Fixture::new("installed");
    let mut files = fixture.files();
    let installed = fixture.installed_proton("");
    files.proton = Proton::Installed(installed.clone());
    let before = snapshot(&installed);
    let mut events = Vec::new();
    let ready = fixture.prepare(&files, &mut events).expect("the setup");
    assert_eq!(ready.proton, installed);
    assert_eq!(
        ready.read_only,
        [fixture.data.join("tools"), installed.clone()]
    );
    assert!(!fixture.data.join("tools/proton").exists());
    assert_eq!(snapshot(&installed), before);
    let calls = fixture.calls();
    assert_eq!(
        calls[1..],
        [
            "host sandbox".to_owned(),
            format!("home {}", fixture.data.join("game/home").display()),
            format!("proton {}", installed.display()),
        ]
    );
    let Some(Event::Plan(plan)) = events.first() else {
        panic!("no plan first: {events:?}")
    };
    assert_eq!(
        plan.get(1),
        Some(&Planned {
            part: Part::Proton,
            version: "GE-Proton9-1".to_owned(),
            is_here: true,
            download: 0,
            size: 0,
        })
    );

    files.proton = Proton::Installed(fixture.scratch.0.join("installed/GE-Proton9-2"));
    let requests = fixture.server.requests().len();
    let result = fixture.prepare(&files, &mut Vec::new());
    assert!(
        matches!(&result, Err(SetupError::ProtonGone { path }) if *path == fixture.scratch.0.join("installed/GE-Proton9-2")),
        "{result:?}"
    );
    assert_eq!(fixture.server.requests().len(), requests);
}

/// A `python3` in a folder of its own that says it is this version. A program of its own writes
/// it: a write handle of this process goes along into every program another test starts meanwhile,
/// and the kernel refuses to start a file open for writing (`Text file busy`, measured 2026-12-13).
fn fake_python(folder: &Path, version: &str) {
    fs::create_dir_all(folder).expect("make the folder");
    let written = process::Command::new("/bin/sh")
        .args([
            "-c",
            r#"printf '#!/bin/sh\necho %s\n' "$2" > "$1" && chmod 755 "$1""#,
            "sh",
        ])
        .arg(folder.join("python3"))
        .arg(version)
        .status()
        .expect("start sh");
    assert!(written.success(), "write python3: {written:?}");
}

#[test]
fn without_python_3_10_the_setup_refuses_before_any_download() {
    let fixture = Fixture::new("python");
    let files = fixture.files();
    let none = fixture.scratch.0.join("no-python");
    let old = fixture.scratch.0.join("python-3.9");
    fs::create_dir_all(&none).expect("make the folder");
    fake_python(&old, "3 9");
    for (folders, found) in [(vec![none.clone()], None), (vec![none, old], Some("3.9"))] {
        let conduct = Conduct {
            python: folders,
            ..fixture.conduct()
        };
        let result = prepare_with(
            &conduct,
            &fixture.tools(),
            &files,
            &fixture.host(),
            &Cancel::default(),
            &mut |_| {},
        );
        assert!(
            matches!(&result, Err(SetupError::NoPython { found: f }) if f.as_deref() == found),
            "{result:?}"
        );
    }
    assert_eq!(fixture.server.requests().len(), 0);

    let new = fixture.scratch.0.join("python-3.10");
    fake_python(&new, "3 10");
    assert!(matches!(python::check(&[new]), Ok(())));
}

#[test]
fn a_prefix_that_was_never_finished_is_made_anew() {
    let fixture = Fixture::new("half");
    let files = fixture.files();
    let half = fixture.data.join("game/prefix/drive_c");
    fs::create_dir_all(&half).expect("make half a prefix");
    fs::write(half.join("junk"), "half of it").expect("write into it");
    fixture.prepare(&files, &mut Vec::new()).expect("the setup");
    assert!(
        !half.join("junk").exists(),
        "the half prefix is still there"
    );
    assert_eq!(fixture.calls().len(), 4);
}

#[test]
fn a_changed_compiler_is_put_back_without_proton_and_never_through_a_link() {
    let fixture = Fixture::new("repair");
    let files = fixture.files();
    let ready = fixture.prepare(&files, &mut Vec::new()).expect("the setup");
    let system32 = ready.prefix.join("drive_c/windows/system32");
    let compiler = system32.join("d3dcompiler_47.dll");
    let builtin = ready.proton.join("files/d3dcompiler_47.dll");
    fs::remove_file(&compiler).expect("remove the dll");
    symlink(&builtin, &compiler).expect("link it into Proton as Proton does");
    fixture
        .prepare(&files, &mut Vec::new())
        .expect("the repair");
    assert_eq!(fs::read(&compiler).expect("the dll"), COMPILER);
    assert_eq!(fs::read(&builtin).expect("Proton's dll"), BUILTIN);
    assert_eq!(fixture.calls().len(), 4, "Proton ran for a missing dll");

    // The game may put a link where Wine's folder was: nothing is written where it leads.
    let outside = fixture.scratch.0.join("outside");
    fs::create_dir_all(&outside).expect("make a folder outside");
    fs::remove_dir_all(&system32).expect("remove Wine's folder");
    symlink(&outside, &system32).expect("put a link in its place");
    fixture
        .prepare(&files, &mut Vec::new())
        .expect("the setup after the link");
    assert_eq!(snapshot(&outside), BTreeMap::new());
    assert!(
        !fs::symlink_metadata(&system32)
            .expect("Wine's folder")
            .is_symlink()
    );
    assert_eq!(fs::read(&compiler).expect("the dll"), COMPILER);
}

/// Once a byte came in, a host that cannot be reached is that host's matter, not being offline.
#[test]
fn a_connection_lost_after_the_first_bytes_is_no_longer_offline() {
    let fixture = Fixture::new("lost");
    let mut files = fixture.files();
    let cancel = Cancel::default();
    let mut report = |_| {};
    let conduct = fixture.conduct();
    let mut arrived = Fetcher {
        conduct: &conduct,
        tools: &fixture.tools(),
        cancel: &cancel,
        report: &mut report,
        received: false,
        missing: files.larp.size,
    };
    arrived
        .fetch(Part::Larp, &files.larp)
        .expect("larp arrives");
    assert!(arrived.received);

    let gone = closed_door();
    let offline = Conduct {
        fetch: fetch::Conduct::through(gone),
        ..fixture.conduct()
    };
    let Proton::Download(proton) = &mut files.proton else {
        unreachable!("the fixture downloads its Proton")
    };
    proton.addresses = vec![format!("http://{gone}/proton")];
    for (received, offline_expected) in [(true, false), (false, true)] {
        let mut fetcher = Fetcher {
            conduct: &offline,
            tools: &fixture.tools(),
            cancel: &cancel,
            report: &mut report,
            received,
            missing: proton.size,
        };
        let was_offline = match fetcher.fetch(Part::Proton, proton) {
            Err(SetupError::Offline { missing, .. }) => {
                assert_eq!(missing, proton.size);
                true
            }
            Err(SetupError::Fetch {
                part: Part::Proton,
                source: FetchError::NoConnection { .. },
                ..
            }) => false,
            other => panic!("{other:?}"),
        };
        assert_eq!(was_offline, offline_expected, "received: {received}");
    }
}

#[test]
fn a_proton_that_needs_another_runtime_is_refused_before_any_download() {
    let fixture = Fixture::new("other-runtime");
    let mut files = fixture.files();
    let installed = fixture.installed_proton("");
    files.proton = Proton::Installed(installed.clone());
    for (manifest, appid) in [
        (
            "\"manifest\"\n{\n  \"require_tool_appid\" \"1628350\"\n}\n",
            Some("1628350"),
        ),
        ("\"manifest\"\n{\n}\n", None),
    ] {
        fs::write(installed.join("toolmanifest.vdf"), manifest).expect("write the manifest");
        let result = fixture.prepare(&files, &mut Vec::new());
        assert!(
            matches!(
                &result,
                Err(SetupError::OtherRuntime { proton, appid: found })
                    if *proton == installed && found.as_deref() == appid
            ),
            "{result:?}"
        );
    }
    assert_eq!(fixture.server.requests().len(), 0);
}

#[test]
fn ge_protons_in_flatpak_steams_folders_are_listed_with_the_native_ones() {
    let fixture = Fixture::new("flatpak-protons");
    let folders = [
        fixture
            .home
            .join(".local/share/Steam/compatibilitytools.d/GE-Proton11-17"),
        fixture.home.join(
            ".var/app/com.valvesoftware.Steam/.local/share/Steam/compatibilitytools.d/GE-Proton11-18",
        ),
        fixture.home.join(
            ".var/app/com.valvesoftware.Steam/data/Steam/compatibilitytools.d/GE-Proton11-19",
        ),
    ];
    for folder in &folders {
        fs::create_dir_all(folder).expect("make a Steam tools folder");
        fs::write(folder.join("proton"), b"#!/usr/bin/env python3\n").expect("write proton");
        fs::write(folder.join("toolmanifest.vdf"), MANIFEST).expect("write the manifest");
    }

    let found = installed_protons(&fixture.home);
    let paths: Vec<PathBuf> = found.iter().map(|proton| proton.path.clone()).collect();
    let expected: Vec<PathBuf> = folders
        .iter()
        .rev()
        .map(|folder| fs::canonicalize(folder).expect("the folder"))
        .collect();
    assert_eq!(paths, expected);
    assert!(found.iter().all(|proton| proton.refused.is_none()));
}

#[test]
fn a_proton_whose_path_holds_a_colon_is_refused() {
    let fixture = Fixture::new("colon-proton");
    let steam = fixture.home.join(".local/share/Steam/compatibilitytools.d");
    let folder = steam.join("GE-Proton11-17:bad");
    fs::create_dir_all(&folder).expect("make a Proton folder");
    fs::write(folder.join("proton"), b"#!/usr/bin/env python3\n").expect("write proton");
    fs::write(folder.join("toolmanifest.vdf"), MANIFEST).expect("write the manifest");
    let real = fs::canonicalize(&folder).expect("the folder");

    let found = installed_protons(&fixture.home);
    assert_eq!(found.len(), 1);
    assert!(
        matches!(&found[0].refused, Some(SetupError::Colon { path }) if *path == real),
        "{:?}",
        found[0].refused
    );
    assert!(matches!(
        check_installed_proton(&real),
        Err(SetupError::Colon { path }) if path == real
    ));

    // A start with the Proton saved refuses it before downloading anything.
    let mut files = fixture.files();
    files.proton = Proton::Installed(real.clone());
    let result = fixture.prepare(&files, &mut Vec::new());
    assert!(
        matches!(&result, Err(SetupError::Colon { path }) if *path == real),
        "{result:?}"
    );
    assert_eq!(fixture.server.requests().len(), 0);
}

#[test]
fn with_the_lists_off_an_older_proton_is_tried_as_it_is_and_places_no_runtime() {
    use std::collections::BTreeSet;

    use crate::engine::list::Overrides;
    use crate::engine::state::Settings;

    let fixture = Fixture::new("older-proton");
    let mut files = fixture.files();
    let installed = fixture.installed_proton("");
    fs::write(
        installed.join("toolmanifest.vdf"),
        b"\"manifest\"\n{\n  \"require_tool_appid\" \"1628350\"\n}\n",
    )
    .expect("write the older manifest");
    files.proton = Proton::Installed(installed.clone());
    assert!(matches!(
        check_installed_proton(&installed),
        Err(SetupError::OtherRuntime { .. })
    ));
    let mut settings = Settings::default();
    settings.lists_off = true;
    let overrides = Overrides::of(&settings);
    check_installed_proton_with(&installed, overrides).expect("accepted with the lists off");

    // The installed list shows it refused with the lists on and accepted with them off.
    let tools = fixture
        .home
        .join(".local/share/Steam/compatibilitytools.d/GE-Proton9-1");
    fs::create_dir_all(&tools).expect("make Steam's tools folder");
    fs::copy(installed.join("proton"), tools.join("proton")).expect("copy proton");
    fs::copy(
        installed.join("toolmanifest.vdf"),
        tools.join("toolmanifest.vdf"),
    )
    .expect("copy the manifest");
    let strict = installed_protons(&fixture.home);
    assert_eq!(strict.len(), 1);
    assert!(matches!(
        strict[0].refused,
        Some(SetupError::OtherRuntime { .. })
    ));
    assert_eq!(
        strict[0].path,
        fs::canonicalize(&tools).expect("the folder")
    );
    let loose = installed_protons_with(&fixture.home, overrides);
    assert_eq!(loose.len(), 1);
    assert!(loose[0].refused.is_none());

    // With the lists on the setup still refuses it before any download.
    let result = fixture.prepare(&files, &mut Vec::new());
    assert!(
        matches!(result, Err(SetupError::OtherRuntime { .. })),
        "{result:?}"
    );
    assert_eq!(fixture.server.requests().len(), 0);
    // With the lists off the setup starts from that Proton as it is and places no runtime.
    files.overrides = overrides;
    let ready = fixture
        .prepare(&files, &mut Vec::new())
        .expect("the older Proton is tried as it is");
    assert_eq!(ready.proton, installed);
    assert!(
        !ready.umu_folders.join("umu/steamrt4").exists(),
        "a runtime SixStar does not bring was placed"
    );
    // SixStar fetched nothing for the older Proton, the runtime included.
    let expected: BTreeSet<String> = [&files.larp, &files.umu, &files.sdl3, &files.shader_compiler]
        .into_iter()
        .map(|package| format!("/{}-{}", package.name, package.version))
        .collect();
    let asked: BTreeSet<String> = fixture
        .server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .collect();
    assert!(asked.is_subset(&expected), "{asked:?}");
    let runtime = format!("/{}-{}", files.runtime.name, files.runtime.version);
    assert!(
        !asked.contains(&runtime),
        "SixStar fetched the runtime for an older Proton: {asked:?}"
    );
}

#[test]
fn a_release_without_what_the_start_needs_is_named() {
    let fixture = Fixture::new("incomplete");
    let mut files = fixture.files();
    files.larp = fixture.package(
        "larp",
        "v9",
        Kind::Zip,
        zip(&[file("Larp/bin/other.exe", b"not larp", 0o755)]),
    );
    let result = fixture.prepare(&files, &mut Vec::new());
    assert!(
        matches!(
            &result,
            Err(SetupError::Incomplete { part: Part::Larp, missing }) if *missing == Path::new("bin/larp.exe")
        ),
        "{result:?}"
    );

    let mut files = fixture.files();
    files.runtime = fixture.package(
        "runtime",
        "4.9",
        Kind::TarXz,
        tar_xz(&[file("SteamLinuxRuntime_4/run", b"#!/bin/sh\n", 0o755)]),
    );
    let result = fixture.prepare(&files, &mut Vec::new());
    assert!(
        matches!(
            &result,
            Err(SetupError::Incomplete { part: Part::ProtonRuntime, missing })
                if *missing == Path::new("SteamLinuxRuntime_4/_v2-entry-point")
        ),
        "{result:?}"
    );
}

/// The game may write its copy of umu's runtime, and never through it the runtime below `tools/`,
/// which the sandbox shows it read-only.
#[test]
fn the_game_writes_its_copy_of_the_runtime_and_never_the_runtime_below_tools() {
    let fixture = Fixture::new("runtime-copy");
    let files = fixture.files();
    let ready = fixture.prepare(&files, &mut Vec::new()).expect("the setup");
    let file = "steamrt4_platform_4.0/files/lib";
    let fetched = fixture
        .data
        .join("tools/runtime/4.0/files/SteamLinuxRuntime_4")
        .join(file);
    let copy = ready.umu_folders.join("umu/steamrt4").join(file);
    let mut sandbox = ready.sandbox(
        &fixture.host(),
        vec![
            "-c".into(),
            "printf changed > \"$1\"".into(),
            "sh".into(),
            copy.clone().into(),
        ],
    );
    sandbox.program = PathBuf::from("/bin/sh");
    let output = fs::File::create(fixture.scratch.0.join("output")).expect("the output file");
    let ended = sandbox
        .start(output)
        .expect("the sandbox")
        .wait()
        .expect("the program's end");
    assert!(ended.success(), "{ended:?}");
    assert_eq!(fs::read(&copy).expect("the copy"), b"changed");
    assert_eq!(
        fs::read(&fetched).expect("the runtime below tools"),
        b"library"
    );
}

/// A cancel ends the copy of umu's runtime, which takes seconds on a disk that cannot share the
/// files' blocks.
#[test]
fn a_cancel_ends_the_copy_of_the_runtime() {
    let fixture = Fixture::new("cancel-copy");
    let files = fixture.files();
    let ready = fixture.prepare(&files, &mut Vec::new()).expect("the setup");
    fs::remove_dir_all(&ready.umu_folders).expect("remove umu's folders");
    let cancel = Cancel::default();
    cancel.cancel();
    let result = prepare_with(
        &fixture.conduct(),
        &fixture.tools(),
        &files,
        &fixture.host(),
        &cancel,
        &mut |_| {},
    );
    assert!(matches!(result, Err(SetupError::Cancelled)), "{result:?}");
    assert!(
        !ready.umu_folders.join("umu/steamrt4").exists(),
        "the runtime was copied after the cancel"
    );
}

/// `/usr/bin/env python3`, umu's first line, passes over a `python3` that may not be run.
#[test]
fn a_python3_that_may_not_be_run_does_not_hide_the_next_one() {
    let fixture = Fixture::new("python-mode");
    let locked = fixture.scratch.0.join("locked");
    fake_python(&locked, "3 12");
    fs::set_permissions(locked.join("python3"), fs::Permissions::from_mode(0o644))
        .expect("take the mark away");
    let new = fixture.scratch.0.join("python-3.12");
    fake_python(&new, "3 12");
    assert!(matches!(python::check(&[locked.clone(), new]), Ok(())));
    assert!(matches!(
        python::check(&[locked]),
        Err(SetupError::NoPython { found: None })
    ));
}
