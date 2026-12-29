//! Drives the whole of `fetch` against a server on this computer. These are unit tests because the
//! way to a server without HTTPS is only compiled into them; `tests/fetch.rs` sees the library as
//! the released program does.

mod archives;
#[cfg(any(target_os = "linux", windows))]
mod larp;
mod limits;
#[cfg(any(target_os = "linux", windows))]
mod mods;
mod network;

use crate::engine::test_server as server;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::net::SocketAddr;
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::{Duration, Instant};

use super::record::Hasher;
use super::*;
use server::Server;

/// A folder that goes away with the test, on the disk the build uses.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let program = env::current_exe().expect("this test program");
        let build = program.ancestors().nth(2).expect("the build folder");
        let root = build
            .join("tmp")
            .join(format!("fetch-{name}-{}", process::id()));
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

fn quick(door: SocketAddr) -> Conduct {
    Conduct {
        silence: Duration::from_secs(60),
        connect: Duration::from_secs(60),
        pauses: [Duration::from_millis(1), Duration::from_millis(2)],
        report_every: Duration::ZERO,
        door: Some(door),
        proxy: None,
    }
}

/// `sha256_of_known_bytes` pins this against the published value.
fn sha256(bytes: &[u8]) -> Sha256 {
    let mut hasher = Hasher::new();
    hasher.update(bytes);
    hasher.finish()
}

/// Bytes that do not repeat with a period a wrong offset could hide behind.
fn noise(length: usize) -> Vec<u8> {
    let mut state = 1_u32;
    std::iter::repeat_with(|| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state.to_be_bytes()[0]
    })
    .take(length)
    .collect()
}

fn package(version: &str, kind: Kind, file: &[u8], addresses: &[String]) -> Package {
    Package {
        name: "tool".to_owned(),
        version: version.to_owned(),
        addresses: addresses.to_vec(),
        size: file.len() as u64,
        sha256: sha256(file),
        kind,
        unpacked_size: 1 << 20,
    }
}

fn plain(version: &str, file: &[u8], addresses: &[String]) -> Package {
    let kind = Kind::File {
        name: "tool.bin".to_owned(),
    };
    package(version, kind, file, addresses)
}

fn fetch_quick(data: &Path, package: &Package, door: SocketAddr) -> Result<PathBuf, FetchError> {
    fetch_with(
        &quick(door),
        data,
        package,
        Existing::Trust,
        &Cancel::default(),
        &mut |_| {},
    )
}

/// Puts a version in place that holds `file` as `tool.bin`.
fn install(data: &Path, version: &str, file: &[u8]) -> PathBuf {
    let server = Server::of(file);
    let package = plain(version, file, &[server.address("tool.bin")]);
    fetch_quick(data, &package, server.door).expect("install a version")
}

/// Everything below a folder with its content, its mode where that counts, and where links lead.
/// On Windows the executable mark lives in the record beside the folder, not on the files.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(
        root: &Path,
        folder: &Path,
        found: &mut BTreeMap<String, String>,
        #[cfg(windows)] executables: &BTreeMap<PathBuf, bool>,
    ) {
        for entry in fs::read_dir(folder).expect("list a folder") {
            let path = entry.expect("a folder entry").path();
            let metadata = fs::symlink_metadata(&path).expect("look at an entry");
            let name = path.strip_prefix(root).expect("a path below the root");
            #[cfg(unix)]
            let mode = metadata.permissions().mode() & 0o7777;
            #[cfg(windows)]
            let mode = if metadata.is_dir()
                || executables.get(&name.to_owned()).copied().unwrap_or(false)
            {
                0o755
            } else {
                0o644
            };
            let what = if metadata.is_symlink() {
                let target = fs::read_link(&path).expect("read a link");
                format!("link {}", target.display())
            } else if metadata.is_dir() {
                #[cfg(unix)]
                walk(root, &path, found);
                #[cfg(windows)]
                walk(root, &path, found, executables);
                "folder".to_owned()
            } else {
                let content = fs::read(&path).expect("read a file");
                format!("{mode:o} {}", String::from_utf8_lossy(&content))
            };
            let key = name
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            found.insert(key, what);
        }
    }
    #[cfg(windows)]
    let executables = executable_names(root);
    let mut found = BTreeMap::new();
    #[cfg(unix)]
    walk(root, root, &mut found);
    #[cfg(windows)]
    walk(root, root, &mut found, &executables);
    found
}

/// The record's files that carry the executable mark, by their place below the files folder.
#[cfg(windows)]
fn executable_names(root: &Path) -> BTreeMap<PathBuf, bool> {
    let Some(record) = [Some(root.to_owned()), root.parent().map(Path::to_owned)]
        .into_iter()
        .flatten()
        .find_map(|folder| fs::read_to_string(folder.join("record.json")).ok())
        .and_then(|text| serde_json::from_str::<super::record::Record>(&text).ok())
    else {
        return BTreeMap::new();
    };
    record
        .entries
        .into_iter()
        .filter_map(|(name, entry)| match entry {
            super::record::Entry::File { executable, .. } => {
                Some((PathBuf::from(name), executable))
            }
            _ => None,
        })
        .collect()
}

fn expected_tree(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|&(name, what)| (name.to_owned(), what.to_owned()))
        .collect()
}

/// The names below `tools/tool/` that a person or the launcher can take for a version.
fn versions(data: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(data.join("tools/tool"))
        .expect("list the versions")
        .map(|entry| entry.expect("a folder entry").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();
    names
}

/// Runs one of the ignored tests of this file in a process of its own.
fn child(test: &str) -> Command {
    let mut command = Command::new(env::current_exe().expect("this test program"));
    command.args([test, "--exact", "--ignored", "--nocapture"]);
    command
}

/// Runs `command` to the end like [`Command::output`], killing the child when it runs longer than
/// `longest`, so a regression that hangs a step fails the test instead of holding the suite.
fn output_within(command: &mut Command, longest: Duration) -> process::Output {
    let mut other = command
        .stdout(process::Stdio::piped())
        .stderr(process::Stdio::piped())
        .spawn()
        .expect("run the other process");
    let stdout = other.stdout.take().expect("the child's stdout is piped");
    let stderr = other.stderr.take().expect("the child's stderr is piped");
    let read_out = std::thread::spawn(move || read_pipe(stdout));
    let read_err = std::thread::spawn(move || read_pipe(stderr));
    let deadline = Instant::now() + longest;
    let status = loop {
        if let Some(status) = other.try_wait().expect("watch the other process") {
            break status;
        }
        if Instant::now() >= deadline {
            drop(other.kill());
            drop(other.wait());
            panic!("the child ran longer than {} seconds", longest.as_secs());
        }
        std::thread::sleep(Duration::from_millis(10));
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

#[test]
fn sha256_of_known_bytes() {
    // The example of FIPS 180-4 for "abc".
    let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(sha256(b"abc").to_string(), expected);
    assert_eq!(expected.parse(), Ok(sha256(b"abc")));
    assert_eq!(expected.to_uppercase().parse(), Ok(sha256(b"abc")));
    for wrong in [
        "",
        &expected[1..],
        &format!("{expected}00"),
        &expected.replace('b', "g"),
    ] {
        assert_eq!(wrong.parse::<Sha256>(), Err(ParseSha256Error), "{wrong}");
    }
}

#[test]
fn a_download_ends_complete_and_the_version_before_is_in_use_until_then() {
    let data = Scratch::new("complete");
    let earlier = install(&data, "1.0", b"earlier");
    let same_name = install(&data, "2.0", b"made from another file");
    let server = Server::of(b"new");
    let new = plain("2.0", b"new", &[server.address("tool.bin")]);

    let mut seen = Vec::new();
    let folder = fetch_with(
        &quick(server.door),
        &data,
        &new,
        Existing::Trust,
        &Cancel::default(),
        &mut |progress| {
            seen.push(progress);
            let before = fs::read(same_name.join("tool.bin")).expect("the version before");
            assert_eq!(before, b"made from another file", "at {progress:?}");
            assert_eq!(versions(&data), ["1.0", "2.0"], "at {progress:?}");
        },
    )
    .expect("fetch the new version");

    assert_eq!(folder, data.join("tools/tool/2.0/files"));
    assert_eq!(tree(&folder), expected_tree(&[("tool.bin", "644 new")]));
    assert_eq!(
        tree(&earlier),
        expected_tree(&[("tool.bin", "644 earlier")])
    );
    assert_eq!(versions(&data), ["1.0", "2.0"]);
    let last_of = |step| seen.iter().rfind(|progress| progress.step == step).copied();
    for step in [Step::Downloading, Step::Checking] {
        let whole = Progress {
            step,
            done: 3,
            total: 3,
        };
        assert_eq!(last_of(step), Some(whole));
    }
}

#[test]
fn nothing_of_the_work_stays_beside_a_complete_version() {
    let data = Scratch::new("tidy");
    install(&data, "1.0", b"file");
    let names: Vec<String> = tree(&data).into_keys().collect();
    assert_eq!(
        names,
        [
            "tools",
            "tools/tool",
            "tools/tool/.1.0.lock",
            "tools/tool/1.0",
            "tools/tool/1.0/files",
            "tools/tool/1.0/files/tool.bin",
            "tools/tool/1.0/record.json",
        ]
    );
}

#[test]
fn a_cancel_ends_every_step_and_keeps_the_version_before() {
    let file = archives::tar_gz(&[("tool", archives::file(b"new", 0o755))]);
    for step in [Step::Downloading, Step::Checking, Step::Unpacking] {
        let data = Scratch::new("cancel");
        let before = install(&data, "2.0", b"before");
        let server = Server::of(&file);
        let new = package("2.0", Kind::TarGz, &file, &[server.address("new")]);
        let cancel = Cancel::default();
        let result = fetch_with(
            &quick(server.door),
            &data,
            &new,
            Existing::Trust,
            &cancel,
            &mut |progress| {
                if progress.step == step {
                    cancel.cancel();
                }
            },
        );
        assert!(
            matches!(result, Err(FetchError::Cancelled)),
            "{step:?}: {result:?}"
        );
        assert_eq!(tree(&before), expected_tree(&[("tool.bin", "644 before")]));
        assert!(!data.join("tools/tool/.2.0.work/new").exists(), "{step:?}");

        let folder = fetch_quick(&data, &new, server.door).expect("the next call");
        assert_eq!(tree(&folder), expected_tree(&[("tool", "755 new")]));
    }
}

#[test]
fn a_cancel_from_another_thread_ends_a_wait_for_a_silent_server() {
    let data = Scratch::new("cancel-wait");
    let cancel = Cancel::default();
    let asked = cancel.clone();
    let server = Server::start(move |_, _, _| {
        asked.cancel();
        std::thread::sleep(Duration::from_secs(60));
        Ok(())
    });
    let new = plain("2.0", b"new", &[server.address("new")]);
    let started = Instant::now();
    let result = fetch_with(
        &quick(server.door),
        &data,
        &new,
        Existing::Trust,
        &cancel,
        &mut |_| {},
    );
    assert!(matches!(result, Err(FetchError::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_complete_version_is_not_loaded_again() {
    let data = Scratch::new("again");
    let server = Server::of(b"file");
    let package = plain("1.0", b"file", &[server.address("file")]);
    for existing in [Existing::Trust, Existing::Trust, Existing::Check] {
        let folder = fetch_with(
            &quick(server.door),
            &data,
            &package,
            existing,
            &Cancel::default(),
            &mut |_| {},
        )
        .expect("fetch the version");
        assert_eq!(tree(&folder), expected_tree(&[("tool.bin", "644 file")]));
    }
    assert_eq!(server.requests().len(), 1);
}

// Its archive holds a symlink, which Windows cannot make without a privilege it gives no normal
// program; the check's other cases run in `an_archive_of_files_folders_and_hard_links...`.
#[cfg(unix)]
#[test]
fn a_check_notices_what_was_changed_or_deleted_and_fetches_anew() {
    type Damage = fn(&Path);
    let file = archives::tar_gz(&[
        ("bin/run", archives::file(b"run me", 0o755)),
        ("empty", archives::folder()),
        ("link", archives::link("bin/run")),
        ("notes", archives::file(b"notes", 0o644)),
    ]);
    let whole = expected_tree(&[
        ("bin", "folder"),
        ("bin/run", "755 run me"),
        ("empty", "folder"),
        ("link", "link bin/run"),
        ("notes", "644 notes"),
    ]);
    let damages: [(&str, Damage); 8] = [
        ("content of the same length", |folder| {
            fs::write(folder.join("notes"), "NOTES").expect("change a file");
        }),
        ("longer content", |folder| {
            fs::write(folder.join("notes"), "notes and more").expect("change a file");
        }),
        ("a deleted file", |folder| {
            fs::remove_file(folder.join("notes")).expect("delete a file");
        }),
        ("a deleted folder", |folder| {
            fs::remove_dir(folder.join("empty")).expect("delete a folder");
        }),
        ("a link to somewhere else", |folder| {
            fs::remove_file(folder.join("link")).expect("delete a link");
            symlink("notes", folder.join("link")).expect("make a link");
        }),
        ("a file in place of a link", |folder| {
            fs::remove_file(folder.join("link")).expect("delete a link");
            fs::write(folder.join("link"), "run me").expect("make a file");
        }),
        ("the executable mark taken away", |folder| {
            fs::set_permissions(folder.join("bin/run"), PermissionsExt::from_mode(0o644))
                .expect("change a mode");
        }),
        ("no record", |folder| {
            fs::remove_file(folder.with_file_name("record.json")).expect("delete the record");
        }),
    ];
    for (what, damage) in damages {
        let data = Scratch::new("check");
        let server = Server::of(&file);
        let package = package("1.0", Kind::TarGz, &file, &[server.address("file")]);
        let call = |existing| {
            fetch_with(
                &quick(server.door),
                &data,
                &package,
                existing,
                &Cancel::default(),
                &mut |_| {},
            )
            .expect("fetch the version")
        };
        let folder = call(Existing::Trust);
        fs::write(folder.join("added later"), "").expect("add a file");
        call(Existing::Check);
        assert_eq!(server.requests().len(), 1, "a file that came later");

        damage(&folder);
        call(Existing::Check);
        assert_eq!(server.requests().len(), 2, "{what}");
        assert_eq!(tree(&folder), whole, "{what}");
    }
}

#[test]
fn a_version_made_from_another_file_is_replaced() {
    let data = Scratch::new("other-file");
    install(&data, "1.0", b"first edition");
    let folder = install(&data, "1.0", b"second edition");
    assert_eq!(
        tree(&folder),
        expected_tree(&[("tool.bin", "644 second edition")])
    );
}

/// Another file takes the place of a version under the same number: what a person put into the old
/// one is kept beside it, also where a kill came right after the switch. Where the record is gone,
/// nothing says what they put there, and all of it is.
#[test]
fn a_persons_file_in_a_replaced_version_is_kept_beside_it() {
    for (case, last) in [
        ("replaced", "second edition"),
        ("killed after the switch", "second edition"),
        ("killed after the switch", "third edition"),
        ("no record", "second edition"),
    ] {
        let data = Scratch::new("own-file");
        let tool = data.join("tools/tool");
        let folder = install(&data, "1.0", b"first edition");
        fs::write(folder.join("own.txt"), b"own").expect("add a file");
        let mut kept = vec![("own.txt", "own")];
        match case {
            "killed after the switch" => {
                let old = data.join("old");
                fs::rename(tool.join("1.0"), &old).expect("take the old one out");
                install(&data, "1.0", b"second edition");
                let work = tool.join(".1.0.work");
                fs::create_dir_all(&work).expect("make the work folder");
                fs::rename(old, work.join("new")).expect("leave the old one in the work");
            }
            "no record" => {
                fs::remove_file(tool.join("1.0/record.json")).expect("delete the record");
                kept.push(("tool.bin", "first edition"));
            }
            _ => {}
        }
        let folder = install(&data, "1.0", last.as_bytes());
        let files = |folder: &Path| -> Vec<(String, String)> {
            let entries = fs::read_dir(folder).expect("list a folder");
            let mut files: Vec<_> = entries
                .map(|entry| {
                    let entry = entry.expect("a folder entry");
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let content = fs::read_to_string(entry.path()).expect("read a file");
                    (name, content)
                })
                .collect();
            files.sort_unstable();
            files
        };
        let expected = |files: &[(&str, &str)]| -> Vec<(String, String)> {
            let files = files.iter();
            files.map(|&(n, c)| (n.into(), c.into())).collect()
        };
        assert_eq!(files(&folder), expected(&[("tool.bin", last)]), "{case}");
        assert_eq!(
            files(&tool.join(".kept-1@1.0/files")),
            expected(&kept),
            "{case}"
        );
        assert!(!tool.join(".1.0.work").exists(), "{case}");
    }
}

/// A replaced version is cut off before each of its last steps in turn. A person's file beside its
/// files folder, there from the start or come right before that step, is kept by the next call; a
/// version without one goes whole. It can take seconds, because each step needs three installs.
#[test]
fn a_persons_file_beside_the_files_of_a_replaced_version_outlives_a_kill_at_any_step() {
    use std::cell::Cell;
    use std::rc::Rc;

    for case in ["there", "comes", "an empty folder"] {
        for step in 0.. {
            let what = format!("{case}, step {step}");
            let data = Scratch::new("own-file-beside");
            let tool = data.join("tools/tool");
            install(&data, "1.0", b"first edition");
            match case {
                "there" => fs::write(tool.join("1.0/note.txt"), b"own").expect("add a file"),
                "an empty folder" => {
                    fs::create_dir_all(tool.join("1.0/empty")).expect("add a folder");
                }
                _ => {}
            }
            let reached = Rc::new(Cell::new(false));
            let act = {
                let reached = Rc::clone(&reached);
                let work = tool.join(".1.0.work");
                let last = if case == "comes" { step + 1 } else { step };
                let mut next = 0;
                move || {
                    let now = next;
                    next += 1;
                    if now == step {
                        reached.set(true);
                        if case == "comes" {
                            // In `old` where the system cannot exchange two folders.
                            let came = ["new", "old"].into_iter().any(|replaced| {
                                fs::write(work.join(replaced).join("note.txt"), b"own").is_ok()
                            });
                            assert!(came, "no replaced version before step {step}");
                        }
                    }
                    if now == last {
                        return Err(io::Error::other("cut off"));
                    }
                    Ok(())
                }
            };
            fault::BEFORE.set(Some(Box::new(act)));
            install(&data, "1.0", b"second edition");
            fault::BEFORE.set(None);
            if !reached.get() {
                // The file, its folder, and at the least one more for the version around them.
                assert!(step >= 3, "{what}");
                break;
            }

            let folder = install(&data, "1.0", b"second edition");
            assert_eq!(
                tree(&folder),
                expected_tree(&[("tool.bin", "644 second edition")]),
                "{what}"
            );
            let mut left = tree(&tool);
            left.retain(|name, _| {
                !name.starts_with("1.0") && name != ".1.0.lock" && !name.ends_with("/record.json")
            });
            let kept: &[_] = if case == "an empty folder" {
                &[]
            } else {
                &[
                    (".kept-1@1.0", "folder"),
                    (".kept-1@1.0/note.txt", "644 own"),
                ]
            };
            assert_eq!(left, expected_tree(kept), "{what}");
        }
    }
}

#[test]
fn only_one_call_works_on_a_version() {
    let data = Scratch::new("busy");
    let server = Server::of(b"file");
    let package = plain("1.0", b"file", &[server.address("file")]);
    let other = plain("2.0", b"file", &[server.address("file")]);
    let mut asked = false;
    fetch_with(
        &quick(server.door),
        &data,
        &package,
        Existing::Trust,
        &Cancel::default(),
        &mut |_| {
            if !asked {
                asked = true;
                let second = fetch_quick(&data, &package, server.door);
                assert!(
                    matches!(&second, Err(FetchError::Busy { name, version })
                        if name == "tool" && version == "1.0"),
                    "{second:?}"
                );
                fetch_quick(&data, &other, server.door).expect("another version");
            }
        },
    )
    .expect("the first call");
    assert!(asked);
    fetch_quick(&data, &package, server.door).expect("a call after the first one");
}

#[test]
fn a_data_folder_that_is_gone_is_not_made() {
    let root = Scratch::new("no-data");
    let data = root.join("drive/data");
    let server = Server::of(b"file");
    let package = plain("1.0", b"file", &[server.address("file")]);
    let result = fetch_quick(&data, &package, server.door);
    assert!(
        matches!(&result, Err(FetchError::File { path, .. }) if *path == data.join("tools")),
        "{result:?}"
    );
    assert_eq!(tree(&root), BTreeMap::new());
}

#[test]
fn a_name_that_could_lead_elsewhere_is_refused() {
    let data = Scratch::new("names");
    let server = Server::of(b"file");
    let good = plain("1.0", b"file", &[server.address("file")]);
    let names = [
        "", ".", "..", ".hidden", "dot.", "a/b", "/abs", "a\\b", "a b", "a\nb", "\u{e9}", "c:",
    ];
    for name in names {
        let wrong = [
            Package {
                name: name.to_owned(),
                ..good.clone()
            },
            Package {
                version: name.to_owned(),
                ..good.clone()
            },
            Package {
                kind: Kind::File {
                    name: name.to_owned(),
                },
                ..good.clone()
            },
        ];
        for package in wrong {
            let result = fetch_quick(&data, &package, server.door);
            assert!(
                matches!(&result, Err(FetchError::BadName { name: found }) if found == name),
                "{name:?}: {result:?}"
            );
        }
    }
    let nowhere = Package {
        addresses: Vec::new(),
        ..good
    };
    let result = fetch_quick(&data, &nowhere, server.door);
    assert!(
        matches!(result, Err(FetchError::NoAddress { .. })),
        "{result:?}"
    );
    assert_eq!(tree(&data), BTreeMap::new());
    assert!(server.requests().is_empty());
}

#[test]
fn a_switch_that_was_killed_half_way_is_undone() {
    let data = Scratch::new("half-switch");
    let before = install(&data, "1.0", b"before");
    let version = data.join("tools/tool/1.0");
    let work = data.join("tools/tool/.1.0.work");
    fs::create_dir_all(work.join("new")).expect("make the work folder");
    fs::rename(&version, work.join("old")).expect("put the version aside");

    let server = Server::start(|_, _, stream| server::head(stream, "404 Not Found", ""));
    let new = plain("1.0", b"new", &[server.address("new")]);
    let result = fetch_quick(&data, &new, server.door);
    assert!(
        matches!(result, Err(FetchError::Status { status: 404, .. })),
        "{result:?}"
    );
    assert_eq!(tree(&before), expected_tree(&[("tool.bin", "644 before")]));
}

#[test]
fn a_download_left_as_a_second_name_of_the_version_is_not_written_through() {
    let data = Scratch::new("left-download");
    let before = install(&data, "1.0", b"before");
    // What a kill between the switch and the clearing of the work leaves of a plain file.
    let work = data.join("tools/tool/.1.0.work");
    fs::create_dir_all(&work).expect("make the work folder");
    fs::hard_link(before.join("tool.bin"), work.join("download")).expect("a second name");

    let server = Server::start(|_, _, stream| server::head(stream, "404 Not Found", ""));
    let new = plain("1.0", b"second edition", &[server.address("new")]);
    let result = fetch_quick(&data, &new, server.door);
    assert!(
        matches!(result, Err(FetchError::Status { status: 404, .. })),
        "{result:?}"
    );
    assert_eq!(tree(&before), expected_tree(&[("tool.bin", "644 before")]));
}

#[test]
fn two_renames_stand_in_where_names_cannot_be_exchanged() {
    let root = Scratch::new("replace");
    let (new, current, old) = (root.join("new"), root.join("current"), root.join("old"));
    for (folder, file) in [(&new, "new"), (&current, "current"), (&old, "left over")] {
        fs::create_dir_all(folder).expect("make a folder");
        fs::write(folder.join(file), "").expect("make a file");
    }
    system::replace(&new, &current, &old).expect("replace the folder");
    assert_eq!(
        tree(&root),
        expected_tree(&[
            ("current", "folder"),
            ("current/new", "644 "),
            ("old", "folder"),
            ("old/current", "644 "),
        ])
    );
    // Nothing to put in its place: the one before comes back.
    system::replace(&new, &current, &old).expect_err("a missing folder");
    assert!(current.join("new").exists());
}

/// A try that ended between the two renames leaves the only copy aside: the next one, which finds
/// nothing to put in its place either, brings it back and never deletes it.
#[cfg(windows)]
#[test]
fn a_second_try_to_replace_a_folder_keeps_the_only_copy() {
    let root = Scratch::new("replace-again");
    let (new, current, old) = (root.join("new"), root.join("current"), root.join("old"));
    fs::create_dir_all(&old).expect("make the folder aside");
    fs::write(old.join("only"), "").expect("make its file");
    system::replace(&new, &current, &old).expect_err("a missing folder");
    assert_eq!(
        tree(&root),
        expected_tree(&[("current", "folder"), ("current/only", "644 ")])
    );
}
