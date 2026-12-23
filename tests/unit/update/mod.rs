//! Drives `update` against servers on this computer, with keys and lists the tests make. These are
//! unit tests because the way to a server without HTTPS is only compiled into them. The lists are
//! signed by real `minisign` 2.0.1 where installed, else the Ed25519 test signer in
//! `tests/support/minisign.rs`.

#[path = "../../support/minisign.rs"]
mod minisign_support;

mod asking;
mod install;
mod launcher;
mod replace;
mod versions;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::engine::test_server::{Request, Server, head, send_whole};

/// Longer than any wait of a check here, so that a loaded build machine is not taken for a fault.
const PATIENCE: Duration = Duration::from_secs(30);
/// What a host that was never asked got.
const NO_PATHS: [&str; 0] = [];

/// A folder that goes away with the test, on the disk the build uses.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let program = env::current_exe().expect("this test program");
        let build = program.ancestors().nth(2).expect("the build folder");
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = build
            .join("tmp")
            .join(format!("update-{name}-{}-{number}", process::id()));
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

/// A key pair without a password, in a folder of its own.
pub(crate) struct Key {
    folder: Scratch,
    /// As a list names it.
    pub(crate) public: String,
    /// The key number as `minisign` writes it in the comment of the public key.
    number: String,
}

impl Key {
    pub(crate) fn new() -> Self {
        let folder = Scratch::new("key");
        minisign(
            &folder,
            &["-G", "-E", "-W", "-p", "key.pub", "-s", "key.sec"],
        );
        let file = fs::read_to_string(folder.path().join("key.pub")).unwrap();
        let mut lines = file.lines();
        let comment = lines.next().unwrap();
        let number = comment.rsplit(' ').next().unwrap().to_owned();
        let public = lines.next().unwrap().to_owned();
        Self {
            folder,
            public,
            number,
        }
    }

    pub(crate) fn sign(&self, list: &[u8]) -> Vec<u8> {
        fs::write(self.folder.path().join("sixstar.json"), list).unwrap();
        minisign(
            &self.folder,
            &["-S", "-W", "-s", "key.sec", "-m", "sixstar.json"],
        );
        fs::read(self.folder.path().join("sixstar.json.minisig")).unwrap()
    }
}

/// Runs the tool with the folder as its home, so that it never sees the real one.
fn minisign(folder: &Scratch, arguments: &[&str]) {
    minisign_support::minisign(folder.path(), arguments);
}

#[cfg(target_os = "linux")]
const SYSTEM_NAME: &str = "linux";
#[cfg(target_os = "windows")]
const SYSTEM_NAME: &str = "windows";
#[cfg(target_os = "macos")]
const SYSTEM_NAME: &str = "macos";

/// A list with one entry of each sort.
fn list(serial: u64) -> Value {
    json!({
        "format": 1,
        "serial": serial,
        "date": "2026-12-11",
        "stale_after": "2027-03-11",
        "next_key": "",
        "launcher": {
            "version": "0.1.0",
            "news": "The first version.",
            "files": [
                { "system": "linux", "file": file("sixstar-0.1.0.AppImage", "plain", 100) },
                { "system": "windows", "file": file("sixstar-0.1.0-windows.zip", "zip", 100) },
                { "system": "macos", "file": file("sixstar-0.1.0-macos.zip", "zip", 100) },
            ],
        },
        "larp": [larp("v1.3.1", "partial", 1000)],
        "proton": { "version": "GE-Proton11-17", "files": [file("proton.tar.gz", "tar.gz", 2000)] },
        "umu": { "version": "1.4.4", "files": [file("umu.tar", "tar", 30)] },
        "sdl3": { "version": "3.4.22", "files": [file("sdl3.zip", "zip", 40)] },
        "d3dcompiler": { "version": "47", "files": [file("d3dcompiler_47.dll", "plain", 50)] },
        "presets": [preset("balanced", "1080p, textures a bit softer.")],
        "fixes": [fix("frame-generation")],
    })
}

fn larp(version: &str, shaders: &str, size: u64) -> Value {
    json!({
        "system": SYSTEM_NAME,
        "maker": "amd",
        "version": version,
        "file": file("larp.zip", "zip", size),
        "shaders_compile_again": shaders,
        "test_build": false,
    })
}

fn file(name: &str, kind: &str, size: u64) -> Value {
    json!({
        "addresses": [format!("https://one.example/{name}")],
        "size": size,
        "sha256": "00112233445566778899aabbccddeeffFFEEDDCCBBAA99887766554433221100",
        "kind": kind,
    })
}

fn preset(id: &str, line: &str) -> Value {
    json!({
        "id": id,
        "name": "Balanced",
        "line": line,
        "memory_from": 7000,
        "memory_to": 9000,
        "ram_from": 16384,
        "cores_from": 6,
        "settings": [{ "name": "--console", "value": "series-s", "source": "larp" }],
    })
}

fn fix(id: &str) -> Value {
    json!({
        "id": id,
        "crash": { "exit_codes": [-2_005_270_523] },
        "cause": "The graphics driver gave up.",
        "setting": { "name": "LARP_FRAME_GENERATION", "value": "off" },
    })
}

/// A host whose files a test puts there, and every request it got.
pub(crate) struct Host {
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    server: Server,
}

impl Host {
    pub(crate) fn new() -> Self {
        Self::answering(|_, _| None)
    }

    /// A host that first lets `answer` try each request, then gives its files.
    fn answering(
        answer: impl Fn(&Request, &mut TcpStream) -> Option<io::Result<()>> + Send + Sync + 'static,
    ) -> Self {
        let files = Arc::new(Mutex::new(BTreeMap::<String, Vec<u8>>::new()));
        let kept = Arc::clone(&files);
        let server = Server::start(move |_, request, stream| {
            if let Some(answered) = answer(request, stream) {
                return answered;
            }
            let name = request.path.trim_start_matches('/');
            let file = kept.lock().unwrap().get(name).cloned();
            match file {
                Some(file) => send_whole(stream, &file),
                None => head(stream, "404 Not Found", "Content-Length: 0\r\n"),
            }
        });
        Self { files, server }
    }

    pub(crate) fn put(&self, name: &str, bytes: &[u8]) {
        self.files
            .lock()
            .unwrap()
            .insert(name.to_owned(), bytes.to_vec());
    }

    /// Puts the list under `name` with its signature beside it.
    pub(crate) fn put_list(&self, name: &str, list: &Value, key: &Key) {
        let bytes = list.to_string().into_bytes();
        self.put(&format!("{name}.minisig"), &key.sign(&bytes));
        self.put(name, &bytes);
    }

    pub(crate) fn address(&self) -> String {
        format!("http://{}/", self.server.door)
    }

    pub(crate) fn paths(&self) -> Vec<String> {
        let requests = self.server.requests();
        requests.into_iter().map(|request| request.path).collect()
    }
}

/// The address of a port nothing listens on.
pub(crate) fn gone() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/", listener.local_addr().unwrap());
    drop(listener);
    address
}

fn pace(day: Duration) -> Pace {
    Pace {
        day,
        connect: Duration::from_secs(5),
        answer: Duration::from_secs(2),
        nap: Duration::from_millis(50),
    }
}

/// A launcher with the test's key, its built-in list `list(10)`, and the events of its thread.
struct Bench {
    folder: Scratch,
    key: Key,
    updates: Updates,
    events: Receiver<Event>,
}

impl Bench {
    fn new(hosts: &[String], daily: bool, day: Duration) -> Self {
        let (folder, key) = (Scratch::new("bench"), Key::new());
        let (updates, events) = open(&folder, &key, hosts, daily, day);
        Self {
            folder,
            key,
            updates,
            events,
        }
    }

    /// Like [`Bench::new`], with the time a host has to send its whole answer.
    fn new_with_answer(hosts: &[String], daily: bool, day: Duration, answer: Duration) -> Self {
        let (folder, key) = (Scratch::new("bench"), Key::new());
        let (updates, events) = open_with_answer(&folder, &key, hosts, daily, day, answer);
        Self {
            folder,
            key,
            updates,
            events,
        }
    }

    /// A new start of the launcher on the same folder.
    fn restart(&mut self, hosts: &[String], daily: bool, day: Duration) {
        (self.updates, self.events) = open(&self.folder, &self.key, hosts, daily, day);
    }

    /// The end of the next check.
    fn checked(&self) -> Checked {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(Event::Checked(checked)) => return checked,
                Ok(Event::Checking) => {}
                Err(error) => panic!("no check ended: {error}"),
            }
        }
    }

    /// Every event within `time`.
    fn events_within(&self, time: Duration) -> Vec<Event> {
        let deadline = Instant::now() + time;
        let mut events = Vec::new();
        while let Ok(event) = self
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            events.push(event);
        }
        events
    }

    fn serial(&self) -> u64 {
        self.updates.with_lists(|lists| lists.current().serial)
    }
}

fn open(
    folder: &Scratch,
    key: &Key,
    hosts: &[String],
    daily: bool,
    day: Duration,
) -> (Updates, Receiver<Event>) {
    open_with_answer(folder, key, hosts, daily, day, Duration::from_secs(2))
}

/// Like [`open`], with the time a host has to send its whole answer.
fn open_with_answer(
    folder: &Scratch,
    key: &Key,
    hosts: &[String],
    daily: bool,
    day: Duration,
    answer: Duration,
) -> (Updates, Receiver<Event>) {
    let mut built_in = list(10);
    if !hosts.is_empty() {
        built_in["hosts"] = json!(hosts);
    }
    let lists = Lists::open_from(folder.path(), &key.public, &built_in.to_string()).unwrap();
    let (sender, events) = mpsc::channel();
    let told = move |event| {
        if let Err(_gone) = sender.send(event) {}
    };
    let mut pace = pace(day);
    pace.answer = answer;
    let updates = Updates::start_with(
        lists,
        folder.path(),
        Some(CardMaker::Amd),
        daily,
        false,
        (Vec::new(), pace, Conduct::RELEASED),
        told,
    )
    .unwrap();
    (updates, events)
}

/// How many checks began among the events.
fn checks(events: &[Event]) -> usize {
    let begun = |event: &&Event| matches!(event, Event::Checking);
    events.iter().filter(begun).count()
}
