//! Drives `engine::builds` against a stand-in forge on this computer: its release list as GitHub
//! and Forgejo answer it, and the archives the releases name. These are unit tests because the way
//! to a server without HTTPS is only compiled into them. Every name of a build, a maker, a
//! repository and an executable here is the test's own.

mod install;
mod lookup;
mod selector;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{Cursor, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use super::*;
use crate::engine::list::System;
use crate::engine::test_server::{Request, Server, head, send_file};

/// A folder that goes away with the test, on the disk the build uses.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let program = env::current_exe().expect("this test program");
        let build = program.ancestors().nth(2).expect("the build folder");
        let root = build
            .join("tmp")
            .join(format!("builds-{name}-{}", process::id()));
        if root.exists() {
            fs::remove_dir_all(&root).expect("clear the old test folder");
        }
        fs::create_dir_all(&root).expect("make the test folder");
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(_leftover) = fs::remove_dir_all(&self.0) {}
    }
}

impl std::ops::Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

/// What the stand-in forge answers at a path.
#[derive(Clone)]
pub(crate) enum Answer {
    /// A body with status 200.
    Body(String),
    /// A file that can be asked for from the middle, under this entity tag.
    File(Vec<u8>),
    /// A file whose every answer ends after this many bytes.
    Cut(Vec<u8>, usize),
    Status(u16),
    /// A redirect to this address.
    #[cfg(any(target_os = "linux", windows))]
    Redirect(String),
    /// Nothing for this long, then the body.
    Late(Duration, String),
}

/// A forge whose answers each test sets by path; a path it was not told of answers 404.
pub(crate) struct Forge {
    server: Server,
    answers: Arc<Mutex<BTreeMap<String, Answer>>>,
}

impl Forge {
    pub(crate) fn start() -> Self {
        let answers: Arc<Mutex<BTreeMap<String, Answer>>> = Arc::default();
        let known = Arc::clone(&answers);
        let server = Server::start(move |_, request, stream| {
            let answer = known
                .lock()
                .expect("the answers")
                .get(&request.path)
                .cloned();
            answer_with(answer, request, stream)
        });
        Self { server, answers }
    }

    pub(crate) fn put(&self, path: &str, answer: Answer) {
        self.answers
            .lock()
            .expect("the answers")
            .insert(path.to_owned(), answer);
    }

    /// The address of `path` on this forge, as a release names its archive.
    pub(crate) fn address(&self, path: &str) -> String {
        self.server.address(path.trim_start_matches('/'))
    }

    /// The paths asked for, in order.
    pub(crate) fn asked(&self) -> Vec<String> {
        self.server
            .requests()
            .into_iter()
            .map(|request| request.path)
            .collect()
    }

    pub(crate) fn pace(&self) -> Pace {
        Pace {
            connect: Duration::from_secs(60),
            answer: Duration::from_secs(60),
            door: Some(self.server.door),
            proxy: None,
        }
    }

    pub(crate) fn conduct(&self) -> Conduct {
        Conduct::through(self.server.door)
    }
}

fn answer_with(
    answer: Option<Answer>,
    request: &Request,
    stream: &mut TcpStream,
) -> std::io::Result<()> {
    let body = |stream: &mut TcpStream, text: &str| {
        let length = text.len();
        head(stream, "200 OK", &format!("Content-Length: {length}\r\n"))?;
        stream.write_all(text.as_bytes())
    };
    match answer {
        None => head(stream, "404 Not Found", "Content-Length: 0\r\n"),
        Some(Answer::Body(text)) => body(stream, &text),
        Some(Answer::File(file)) => send_file(stream, request, &file, "\"v1\"", None),
        Some(Answer::Cut(file, cut)) => send_file(stream, request, &file, "\"v1\"", Some(cut)),
        Some(Answer::Status(status)) => head(
            stream,
            &format!("{status} Refused"),
            "Content-Length: 0\r\n",
        ),
        #[cfg(any(target_os = "linux", windows))]
        Some(Answer::Redirect(target)) => head(
            stream,
            "302 Found",
            &format!("Location: {target}\r\nContent-Length: 0\r\n"),
        ),
        Some(Answer::Late(wait, text)) => {
            thread::sleep(wait);
            body(stream, &text)
        }
    }
}

/// A build of the test's own, offered on Linux to every card.
fn build(id: &str, repository: &str, executable: &str) -> Build {
    Build {
        id: id.to_owned(),
        name: "Fast build".to_owned(),
        line: "A larp fork made for speed.".to_owned(),
        repository: repository.to_owned(),
        executable: executable.to_owned(),
        tag_prefix: None,
        tag_suffix: None,
        other_suffixes: Vec::new(),
        archive_name: None,
        archive_parts: None,
        systems: vec![System::Linux],
        makers: vec![],
        not_makers: vec![],
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: Engine::Larp,
    }
}

/// A release as GitHub's and Forgejo's lists write it, with a field or two of theirs that a
/// lookup leaves aside; each asset is its name, its size and its address.
pub(crate) fn release(
    tag: &str,
    prerelease: bool,
    published: &str,
    assets: &[(&str, u64, String)],
) -> Value {
    let assets: Vec<Value> = assets
        .iter()
        .map(|(name, size, address)| {
            json!({
                "id": 7,
                "name": name,
                "size": size,
                "download_count": 3,
                "browser_download_url": address,
            })
        })
        .collect();
    json!({
        "id": 1,
        "tag_name": tag,
        "name": format!("Fast {tag}"),
        "body": "What is new.",
        "draft": false,
        "prerelease": prerelease,
        "created_at": published,
        "published_at": published,
        "assets": assets,
    })
}

/// The release list at the path a lookup of `repository` asks, as the test's door shows it.
fn releases_path(repository: &str) -> String {
    let (host, rest) = repository
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .expect("a repository address");
    if host == "github.com" {
        format!("/api.github.com/repos/{rest}/releases")
    } else {
        format!("/{host}/api/v1/repos/{rest}/releases")
    }
}

/// One entry of an archive: its name and content, executable or not; a name ending in `/` or `\`
/// is a folder.
type Packed<'a> = (&'a str, &'a [u8], bool);

fn zip_of(entries: &[Packed<'_>]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, content, executable) in entries {
        let mode = if executable { 0o755 } else { 0o644 };
        let options = SimpleFileOptions::default().unix_permissions(mode);
        if name.ends_with(['/', '\\']) {
            archive.add_directory(name, options).expect("pack a folder");
        } else {
            archive.start_file(name, options).expect("pack a file");
            archive.write_all(content).expect("write a file");
        }
    }
    archive.finish().expect("end the archive").into_inner()
}

/// Serves one release of `repository` holding `archive` as its one asset, and gives what a lookup
/// finds for it.
fn serve(forge: &Forge, build: &Build, tag: &str, published: &str, archive: &[u8]) -> Release {
    let path = format!("/files/{tag}/fast-win64.zip");
    forge.put(&path, Answer::File(archive.to_vec()));
    let size = archive.len() as u64;
    let list = json!([release(
        tag,
        false,
        published,
        &[("fast-win64.zip", size, forge.address(&path))]
    )]);
    forge.put(
        &releases_path(&build.repository),
        Answer::Body(list.to_string()),
    );
    Newest::default()
        .look_up_with(&forge.pace(), build, &Cancel::default())
        .expect("find the release")
        .clone()
}

/// Everything below a folder with its content, and where links lead.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, folder: &Path, found: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(folder).expect("list a folder") {
            let path = entry.expect("a folder entry").path();
            let metadata = fs::symlink_metadata(&path).expect("look at an entry");
            let what = if metadata.is_symlink() {
                let target = fs::read_link(&path).expect("read a link");
                format!("link {}", target.display())
            } else if metadata.is_dir() {
                walk(root, &path, found);
                "folder".to_owned()
            } else {
                let content = fs::read(&path).expect("read a file");
                String::from_utf8_lossy(&content).into_owned()
            };
            let name = path.strip_prefix(root).expect("a path below the root");
            let key = name
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            found.insert(key, what);
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

fn expected(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|&(name, what)| (name.to_owned(), what.to_owned()))
        .collect()
}

/// Folder keys for the two fixture sources, computed independently from their JSON.
fn key(id: &str) -> &'static str {
    match id {
        "fast" => "bbb4f76577360588cc16678bf4d6997075963af911dbbe3393a11d41420133ee",
        "other" => "5944ac24397eba474ed563462ac58f0c5a143c9bd81eeebcdcc66444347af595",
        _ => panic!("unknown fixture {id}"),
    }
}

/// The maker folder of a source whose key is `key`: sixteen of its digits on Windows, all sixty-four
/// elsewhere.
pub(crate) fn maker_folder(key: &str) -> String {
    let digits = if cfg!(windows) { 16 } else { 64 };
    format!("maker-{}", &key[..digits])
}

fn versions(data: &Path, id: &str) -> Vec<String> {
    let Ok(entries) = fs::read_dir(data.join("tools").join(maker_folder(key(id)))) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|entry| entry.expect("a folder entry").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();
    names
}

/// Runs one of the ignored tests of this module in a process of its own.
fn child(test: &str) -> Command {
    let mut command = Command::new(env::current_exe().expect("this test program"));
    command.args([test, "--exact", "--ignored", "--nocapture"]);
    command
}

/// Runs `command` to its end, killing it after `longest`, so that a hang fails the test.
fn output_within(command: &mut Command, longest: Duration) -> process::Output {
    let mut other = command
        .stdout(process::Stdio::piped())
        .stderr(process::Stdio::piped())
        .spawn()
        .expect("run the other process");
    let stdout = other.stdout.take().expect("the child's stdout is piped");
    let stderr = other.stderr.take().expect("the child's stderr is piped");
    let read_out = thread::spawn(move || read_pipe(stdout));
    let read_err = thread::spawn(move || read_pipe(stderr));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = other.try_wait().expect("watch the other process") {
            break status;
        }
        if started.elapsed() >= longest {
            drop(other.kill());
            drop(other.wait());
            panic!("the child ran longer than {} seconds", longest.as_secs());
        }
        thread::sleep(Duration::from_millis(10));
    };
    process::Output {
        status,
        stdout: read_out.join().expect("the stdout reader"),
        stderr: read_err.join().expect("the stderr reader"),
    }
}

/// Reads a pipe to its end, so that a child writing more than a pipe's buffer cannot block.
fn read_pipe(mut pipe: impl std::io::Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    drop(pipe.read_to_end(&mut bytes));
    bytes
}
