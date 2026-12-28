//! Drives `sixstar-list` against files and servers the tests make themselves.

#[path = "../../support/minisign.rs"]
mod minisign_support;

mod addresses;
mod drafts;
mod git_steps;
mod handover;
mod making;
mod refusing;
mod reporting;
mod server;

use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

use crate::Options;
use crate::remote::{Fetched, Http, Remote};

/// A zip of the given members, stored with default options.
pub(crate) fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write as _;

    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .expect("start a zip member");
        writer.write_all(bytes).expect("write a zip member");
    }
    writer.finish().expect("finish the zip").into_inner()
}

/// The lowercase hexadecimal SHA-256 of the bytes.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) use server::Server;

/// A folder that goes away with the test, on the disk the build uses.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let program = env::current_exe().expect("this test program");
        let build = program.ancestors().nth(2).expect("the build folder");
        let root = build.join("tmp").join(format!(
            "sixstar-list-{name}-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        if root.exists() {
            fs::remove_dir_all(&root).expect("clear the old test folder");
        }
        fs::create_dir_all(&root).expect("make the test folder");
        Self(root)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

/// The path as the report writes it in a shell command: single quotes around a path that holds
/// whitespace, and around any Windows path because of its backslash.
pub(crate) fn command_word(path: &Path) -> String {
    let text = path.display().to_string();
    if cfg!(windows) || text.chars().any(char::is_whitespace) {
        format!("'{text}'")
    } else {
        text
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

pub(crate) const LARP_PATH: &str = "/releases/larp/v1.3.2/larp-v1.3.2-linux-linux-FULL.zip";
pub(crate) const LARP_SUMS: &str = "/releases/larp/v1.3.2/SHA256SUMS.txt";
pub(crate) const LAUNCHER_PATH: &str = "/files/sixstar-0.2.0.AppImage";
pub(crate) const PROTON_PATH: &str = "/files/GE-Proton11-17-x86_64.tar.gz";
pub(crate) const UMU_PATH: &str = "/files/umu-launcher-1.4.4-zipapp.tar";
pub(crate) const SDL3_PATH: &str = "/files/SDL3-3.4.22-win32-x64.zip";
pub(crate) const CAB_PATH: &str = "/files/61d.cab";

pub(crate) const LAUNCHER_BYTES: &[u8] = b"launcher-bytes";
pub(crate) const LARP_BYTES: &[u8] = b"larp-bytes";
pub(crate) const PROTON_BYTES: &[u8] = b"proton-bytes";
pub(crate) const UMU_BYTES: &[u8] = b"umu-bytes";
pub(crate) const SDL3_BYTES: &[u8] = b"sdl3-bytes";
pub(crate) const CAB_BYTES: &[u8] = b"cab-bytes";

/// `sha256sum` of the bytes above.
pub(crate) const LAUNCHER_SHA: &str =
    "10a5e020a1c50e140f75dd60d743ef2479f5fe5f5de5150e8d1e4c5bf1fa026d";
pub(crate) const LARP_SHA: &str =
    "3635b5f7c0414e3a773bdfc97dfa4a49f8ee1d6f64dc1f7638e2360c70037ec0";
pub(crate) const PROTON_SHA: &str =
    "0120dd32df543c7da66f3a96c07b8696f7eb7e5d2c30d405e21902243949c97d";
pub(crate) const UMU_SHA: &str = "e9f3c10758c667766b84238cf17fc04da7319ae129d2a31065ca3ac8c4b732d5";
pub(crate) const SDL3_SHA: &str =
    "ddd1f9aec193afaaf1ff6d1eeca4c5d5451d8ce15b2ba6988709961ed8cdc6e2";
pub(crate) const CAB_SHA: &str = "e930b28c5aeda1e675def19d39f123c028113f8ca2914987b91d88f074e1dc25";

/// The approved GitHub list host the default fixture names.
pub(crate) const GITHUB_HOST: &str = "https://raw.githubusercontent.com/cld0x67/sixstar/list/";
/// The gtahub list host.
pub(crate) const GTAHUB_HOST: &str = "https://git.gtahub.st/cloudy/sixstar/raw/branch/list/";
/// The Tangled list host.
pub(crate) const TANGLED_HOST: &str = "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=";
/// The GitFlic list host.
pub(crate) const GITFLIC_HOST: &str =
    "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=";
/// The four list hosts the built-in list names, in order.
pub(crate) const BUILT_IN_HOSTS: [&str; 4] = [GITHUB_HOST, GTAHUB_HOST, TANGLED_HOST, GITFLIC_HOST];
/// An invented list host, for tests of several hosts.
pub(crate) const MIRROR_HOST: &str = "https://mirror.example/list/";

/// Where the local server stands in for the hosts the fixtures name; each answers 404 until a
/// test puts a list there.
pub(crate) const HOST_PATHS: [(&str, &str); 5] = [
    (GITHUB_HOST, "/github/"),
    (GTAHUB_HOST, "/gtahub/"),
    (TANGLED_HOST, "/tangled/"),
    (GITFLIC_HOST, "/gitflic/"),
    (MIRROR_HOST, "/mirror/"),
];

/// Maps the draft's public addresses onto the local server, keeping the public address as the
/// one the tool records.
pub(crate) struct Local {
    door: SocketAddr,
    http: Http,
}

impl Local {
    pub(crate) fn new(server: &Server) -> Self {
        Self {
            door: server.door(),
            http: Http::new().expect("an HTTP client"),
        }
    }

    fn local(&self, address: &str) -> String {
        let path = HOST_PATHS
            .iter()
            .find_map(|(host, path)| {
                address
                    .strip_prefix(host)
                    .map(|rest| format!("{path}{rest}"))
            })
            .or_else(|| {
                address
                    .strip_prefix("https://files.example")
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| panic!("an address of the fixture: {address}"));
        format!("http://{}{path}", self.door)
    }
}

impl Remote for Local {
    fn fetch(&self, address: &str) -> Result<Fetched, String> {
        let mut fetched = self.http.fetch(&self.local(address))?;
        fetched.address = address.to_owned();
        Ok(fetched)
    }

    fn load(&self, address: &str) -> Result<(Fetched, Vec<u8>), String> {
        let (mut fetched, bytes) = self.http.load(&self.local(address))?;
        fetched.address = address.to_owned();
        Ok((fetched, bytes))
    }

    fn text(&self, address: &str) -> Result<String, String> {
        self.http.text(&self.local(address))
    }

    fn served(&self, address: &str, limit: usize) -> Result<Option<String>, String> {
        self.http.served(&self.local(address), limit)
    }
}

pub(crate) fn entry(path: &str, kind: &str) -> Value {
    json!({
        "addresses": [format!("https://files.example{path}")],
        "kind": kind,
    })
}

/// The hand-written draft the standard fixture makes, without a serial.
pub(crate) fn draft() -> Value {
    json!({
        "format": 1,
        "date": "2026-12-15",
        "stale_after": "2027-03-15",
        "next_key": "",
        "hosts": [GITHUB_HOST],
        "launcher": {
            "version": "0.2.0",
            "news": "Plays sooner.",
            "files": [{ "system": "linux", "file": entry(LAUNCHER_PATH, "plain") }],
        },
        "larp": [{
            "system": "linux",
            "maker": "amd",
            "version": "v1.3.2",
            "file": entry(LARP_PATH, "zip"),
            "shaders_compile_again": "full",
            "test_build": false,
        }],
        "proton": {
            "version": "GE-Proton11-17",
            "files": [entry(PROTON_PATH, "tar.gz")],
        },
        "umu": {
            "version": "1.4.4",
            "files": [entry(UMU_PATH, "tar")],
        },
        "sdl3": {
            "version": "3.4.22",
            "files": [entry(SDL3_PATH, "zip")],
        },
        "d3dcompiler": {
            "version": "47",
            "files": [entry(CAB_PATH, "plain")],
        },
        "presets": [{
            "id": "balanced",
            "name": "Balanced",
            "line": "1080p, textures a bit softer. Made for 8 GB cards.",
            "memory_from": 7000,
            "memory_to": 9000,
            "ram_from": 16384,
            "cores_from": 6,
            "settings": [{ "name": "--console", "value": "series-s", "source": "larp" }],
        }],
        "fixes": [{
            "id": "frame-generation",
            "crash": { "exit_codes": [-2_005_270_523] },
            "cause": "The graphics driver gave up.",
            "setting": { "name": "LARP_FRAME_GENERATION", "value": "off" },
        }],
    })
}

/// The standard fixture with the bytes the server serves for each file.
pub(crate) fn serve(server: &Server) {
    server.put(LAUNCHER_PATH, LAUNCHER_BYTES);
    server.put(LARP_PATH, LARP_BYTES);
    server.put(PROTON_PATH, PROTON_BYTES);
    server.put(UMU_PATH, UMU_BYTES);
    server.put(SDL3_PATH, SDL3_BYTES);
    server.put(CAB_PATH, CAB_BYTES);
    server.put(
        LARP_SUMS,
        format!(
            "{}  larp-v1.3.2-linux-linux-FULL.zip\n",
            LARP_SHA.to_uppercase()
        )
        .as_bytes(),
    );
}

/// A list that the launcher of today accepts, with number `serial`.
pub(crate) fn before(serial: u64) -> Value {
    let zero = |n: &str| n.repeat(32);
    json!({
        "format": 1,
        "serial": serial,
        "date": "2026-12-01",
        "stale_after": "2027-03-01",
        "next_key": "",
        "hosts": [GITHUB_HOST],
        "launcher": {
            "version": "0.1.0",
            "news": "Old news.",
            "files": [{
                "system": "linux",
                "file": {
                    "addresses": ["https://files.example/old/sixstar.AppImage"],
                    "size": 10,
                    "sha256": zero("00"),
                    "kind": "plain",
                },
            }],
        },
        "larp": [{
            "system": "linux",
            "maker": "amd",
            "version": "v1.3.1",
            "file": {
                "addresses": ["https://files.example/old/larp.zip"],
                "size": 20,
                "sha256": zero("11"),
                "kind": "zip",
            },
            "shaders_compile_again": "full",
            "test_build": false,
        }],
        "proton": {
            "version": "GE-Proton11-16",
            "files": [{
                "addresses": ["https://files.example/old/proton.tar.gz"],
                "size": 30,
                "sha256": zero("22"),
                "kind": "tar.gz",
            }],
        },
        "umu": {
            "version": "1.4.3",
            "files": [{
                "addresses": ["https://files.example/old/umu.tar"],
                "size": 40,
                "sha256": zero("33"),
                "kind": "tar",
            }],
        },
        "sdl3": {
            "version": "3.4.21",
            "files": [{
                "addresses": ["https://files.example/old/sdl3.zip"],
                "size": 50,
                "sha256": zero("44"),
                "kind": "zip",
            }],
        },
        "d3dcompiler": {
            "version": "47",
            "files": [{
                "addresses": ["https://files.example/old/d3d.cab"],
                "size": 60,
                "sha256": zero("55"),
                "kind": "plain",
            }],
        },
        "presets": [{
            "id": "balanced",
            "name": "Balanced",
            "line": "Old line.",
            "memory_from": 7000,
            "memory_to": 9000,
            "ram_from": 16384,
            "cores_from": 6,
            "settings": [{ "name": "--console", "value": "series-s", "source": "larp" }],
        }],
        "fixes": [{
            "id": "old-fix",
            "crash": { "exit_codes": [-1] },
            "cause": "Old cause.",
            "setting": { "name": "LARP_HDR", "value": "0" },
        }],
    })
}

pub(crate) fn write_json(folder: &Path, name: &str, value: &Value) -> PathBuf {
    let path = folder.join(name);
    fs::write(&path, value.to_string()).expect("write the fixture");
    path
}

pub(crate) fn options(draft: &Path, out: &Path) -> Options {
    Options {
        draft: draft.to_owned(),
        out: out.to_owned(),
        before: None,
        key: PathBuf::from("sixstar.key"),
        signing_key: None,
    }
}

pub(crate) fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).expect("read the written list")).expect("parse JSON")
}
