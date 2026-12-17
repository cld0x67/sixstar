//! Folders, keys and lists of a test's own.

#[path = "../support/minisign.rs"]
mod minisign_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};
use sixstar::engine::list::{Accepted, List, Lists, Refused};

/// A folder that is gone when the test ends.
pub(crate) struct Folder(PathBuf);

impl Folder {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "list-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

/// A key pair without a password, in a folder of its own.
pub(crate) struct Key {
    folder: Folder,
    /// As a list names it.
    pub(crate) public: String,
}

impl Key {
    pub(crate) fn new() -> Self {
        Self::make(&["-E"])
    }

    /// A key of the kind the tool makes unless told otherwise.
    pub(crate) fn slh_dsa() -> Self {
        Self::make(&[])
    }

    fn make(kind: &[&str]) -> Self {
        let folder = Folder::new();
        minisign(
            &folder,
            &[&["-G", "-W", "-p", "key.pub", "-s", "key.sec"], kind].concat(),
        );
        let file = fs::read_to_string(folder.path().join("key.pub")).unwrap();
        let public = file.lines().nth(1).unwrap().to_owned();
        Self { folder, public }
    }

    pub(crate) fn sign(&self, list: &[u8]) -> Vec<u8> {
        self.sign_with(list, &[])
    }

    pub(crate) fn sign_with(&self, list: &[u8], options: &[&str]) -> Vec<u8> {
        fs::write(self.folder.path().join("sixstar.json"), list).unwrap();
        let command = ["-S", "-W", "-s", "key.sec", "-m", "sixstar.json"];
        let out = ["-x", "sixstar.json.minisig"];
        minisign(&self.folder, &[&command, &out[..], options].concat());
        fs::read(self.folder.path().join("sixstar.json.minisig")).unwrap()
    }
}

/// Runs the tool with the folder as its home, so that it never sees the real one.
fn minisign(folder: &Folder, arguments: &[&str]) {
    minisign_support::minisign(folder.path(), arguments);
}

/// Whether a real `minisign` of the version that reads these keys is installed.
pub(crate) fn real_minisign() -> bool {
    minisign_support::real_available()
}

/// A launcher with a key of its own and a built-in list with number 10.
pub(crate) struct Bench {
    pub(crate) folder: Folder,
    pub(crate) key: Key,
    pub(crate) lists: Lists,
}

impl Bench {
    pub(crate) fn new() -> Self {
        let (folder, key) = (Folder::new(), Key::new());
        let lists = open(&folder, &key);
        Self { folder, key, lists }
    }

    /// Signs a list with the launcher's key and hands it in.
    pub(crate) fn accept(&mut self, list: &Value) -> Result<Accepted, Refused> {
        let list = list.to_string();
        let signature = self.key.sign(list.as_bytes());
        self.lists.accept(list.as_bytes(), &signature)
    }

    /// The list this launcher has after it took `list`.
    pub(crate) fn read(list: &Value) -> List {
        let mut bench = Self::new();
        assert_eq!(bench.accept(list).unwrap(), Accepted::New);
        bench.lists.current().clone()
    }

    /// The reason this launcher gives for not taking `list`.
    pub(crate) fn refuse(list: &Value) -> String {
        let mut bench = Self::new();
        let refused = bench.accept(list).unwrap_err().to_string();
        assert_eq!(bench.lists.current().serial, 10, "{refused}");
        assert!(!kept(&bench.folder).exists(), "{refused}");
        refused
    }

    pub(crate) fn restart(&mut self) {
        self.lists = open(&self.folder, &self.key);
    }
}

pub(crate) fn open(folder: &Folder, key: &Key) -> Lists {
    Lists::open_from(folder.path(), &key.public, &list(10).to_string()).unwrap()
}

pub(crate) fn kept(folder: &Folder) -> PathBuf {
    folder.path().join("list.json")
}

/// A list with one entry of each sort, nothing of it left out.
pub(crate) fn list(serial: u64) -> Value {
    json!({
        "format": 1,
        "serial": serial,
        "date": "2026-12-11",
        "stale_after": "2027-03-11",
        "next_key": "",
        "launcher": {
            "version": "0.2.0",
            "news": "Plays sooner.",
            "files": [{ "system": "linux", "file": file("sixstar.AppImage", "plain") }],
        },
        "larp": [larp("linux", "amd")],
        "proton": { "version": "GE-Proton11-17", "files": [file("proton.tar.gz", "tar.gz")] },
        "umu": { "version": "1.4.4", "files": [file("umu.tar.xz", "tar.xz")] },
        "sdl3": { "version": "3.4.0", "files": [file("sdl3.zip", "zip")] },
        "d3dcompiler": {
            "version": "47",
            "files": [file("one.dll", "plain"), file("two.dll", "tar.zst")],
        },
        "presets": [preset("balanced")],
        "fixes": [fix("frame-generation")],
    })
}

pub(crate) fn larp(system: &str, maker: &str) -> Value {
    json!({
        "system": system,
        "maker": maker,
        "version": "v1.3.1-linux-rc.4",
        "file": file("larp.zip", "zip"),
        "shaders_compile_again": "partial",
        "test_build": true,
    })
}

pub(crate) fn file(name: &str, kind: &str) -> Value {
    json!({
        "addresses": [
            format!("https://one.example/{name}"),
            format!("https://two.example/{name}?raw=1"),
        ],
        "size": 1234,
        "sha256": "00112233445566778899aabbccddeeffFFEEDDCCBBAA99887766554433221100",
        "kind": kind,
    })
}

pub(crate) fn preset(id: &str) -> Value {
    json!({
        "id": id,
        "name": "Balanced",
        "line": "1080p, textures a bit softer. Made for 8 GB cards.",
        "memory_from": 7000,
        "memory_to": 9000,
        "ram_from": 16384,
        "cores_from": 6,
        "settings": [{ "name": "--console", "value": "series-s", "source": "larp" }],
    })
}

pub(crate) fn fix(id: &str) -> Value {
    json!({
        "id": id,
        "crash": { "exit_codes": [-2_005_270_523] },
        "cause": "The graphics driver gave up.",
        "setting": { "name": "LARP_FRAME_GENERATION", "value": "off" },
    })
}

/// A build offered on Linux and Windows to every card but AMD's.
pub(crate) fn build(id: &str) -> Value {
    json!({
        "id": id,
        "name": "Fast build",
        "line": "A larp fork made for speed.",
        "repository": "https://forge.example/maker/fast",
        "executable": "bin/fast.exe",
        "systems": ["linux", "windows"],
        "not_makers": ["amd"],
    })
}

/// A curated mod with one zip that installs two of its files.
pub(crate) fn curated(id: &str) -> Value {
    let mut zip = file("trainer.zip", "zip");
    zip["installed"] = json!(["Trainer/trainer.asi", "Trainer/trainer.ini"]);
    json!({
        "id": id,
        "name": "Trainer",
        "line": "Spawns cars and changes the weather.",
        "licence": "GPL-3.0-or-later",
        "credits": "Made by the trainer's makers.",
        "files": [zip],
    })
}
