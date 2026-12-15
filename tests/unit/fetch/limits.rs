//! Kills, a full disk, and memory. Each of these needs a process of its own, so the first half of
//! this file are tests that start the ignored ones of the second half.

#[cfg(target_os = "linux")]
use std::ffi::OsStr;
#[cfg(target_os = "linux")]
use std::io::Write;
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::thread;

use super::archives::{file, folder, tar_gz};
#[cfg(target_os = "linux")]
use super::server::head;
use super::server::send_file;
use super::*;

const DATA: &str = "SIXSTAR_TEST_DATA";
const DOOR: &str = "SIXSTAR_TEST_DOOR";
const EVENT: &str = "SIXSTAR_TEST_EVENT";
#[cfg(unix)]
const SIGABRT: i32 = 6;

fn variable(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("{name} is set by the test that starts this one"))
}

/// The same package in both processes: an archive of a few entries. Windows cannot make the
/// symlink of the Unix fixture without a privilege it gives no normal program, so there the second
/// name of `run` is a hard link.
#[cfg(unix)]
fn new_version(door: SocketAddr) -> (Package, Vec<u8>) {
    let file = tar_gz(&[
        ("bin/run", file(b"run me", 0o755)),
        ("bin/link", super::archives::link("run")),
        ("empty", folder()),
        ("notes", file(b"notes", 0o644)),
    ]);
    let address = format!("http://{door}/new");
    (package("2.0", Kind::TarGz, &file, &[address]), file)
}

#[cfg(windows)]
fn new_version(door: SocketAddr) -> (Package, Vec<u8>) {
    let file = tar_gz(&[
        ("bin/run", file(b"run me", 0o755)),
        ("bin/link", super::archives::second_name("bin/run")),
        ("empty", folder()),
        ("notes", file(b"notes", 0o644)),
    ]);
    let address = format!("http://{door}/new");
    (package("2.0", Kind::TarGz, &file, &[address]), file)
}

#[cfg(unix)]
fn new_tree() -> BTreeMap<String, String> {
    expected_tree(&[
        ("bin", "folder"),
        ("bin/link", "link run"),
        ("bin/run", "755 run me"),
        ("empty", "folder"),
        ("notes", "644 notes"),
    ])
}

#[cfg(windows)]
fn new_tree() -> BTreeMap<String, String> {
    expected_tree(&[
        ("bin", "folder"),
        ("bin/link", "755 run me"),
        ("bin/run", "755 run me"),
        ("empty", "folder"),
        ("notes", "644 notes"),
    ])
}

/// What a kill left: the version in use is whole, old or new, and the next call completes.
fn assert_survived(data: &Path, package: &Package, door: SocketAddr, what: &str) {
    let in_use = data.join("tools/tool/2.0/files");
    let old = expected_tree(&[("tool.bin", "644 before")]);
    if in_use.exists() {
        let found = tree(&in_use);
        assert!(found == old || found == new_tree(), "{what}: {found:?}");
    } else {
        // A system that cannot exchange folders puts the version before aside first; a kill
        // between its two renames leaves it in the work folder for the next call to restore.
        assert!(
            data.join("tools/tool/.2.0.work/old").exists(),
            "{what}: the version in use is gone with nothing to restore"
        );
    }
    let next = fetch_quick(data, package, door).unwrap_or_else(|error| panic!("{what}: {error}"));
    assert_eq!(tree(&next), new_tree(), "{what}");
    assert_eq!(versions(data), ["2.0"], "{what}");
    assert!(!data.join("tools/tool/.2.0.work").exists(), "{what}");
}

#[test]
fn killed_at_any_step_the_version_in_use_is_whole_and_the_next_call_completes() {
    let server = Server::start(|_, request, stream| {
        let (_, file) = new_version(stream.local_addr()?);
        send_file(stream, request, &file, "\"v1\"", None)
    });
    let (package, _) = new_version(server.door);
    let mut kills = 0;
    loop {
        let data = Scratch::new("killed");
        install(&data, "2.0", b"before");
        let mut other = child("engine::fetch::tests::limits::dies_at_an_event");
        other.env(DATA, &*data);
        other.env(DOOR, server.door.to_string());
        other.env(EVENT, kills.to_string());
        let output = output_within(&mut other, Duration::from_secs(60));
        if output.status.success() {
            break;
        }
        #[cfg(unix)]
        assert_eq!(output.status.signal(), Some(SIGABRT), "{output:?}");
        // A panic ends a test binary with code 101; any other failure is the abort.
        #[cfg(windows)]
        assert!(
            !output.status.success() && output.status.code() != Some(101),
            "{output:?}"
        );
        assert_survived(&data, &package, server.door, &format!("event {kills}"));
        kills += 1;
    }
    // A download of one piece, its check and four entries report more often than this.
    assert!(kills > 8, "{kills}");
}

#[test]
fn killed_at_any_moment_the_version_in_use_is_whole_and_the_next_call_completes() {
    for delay in 0..24 {
        let data = Scratch::new("sigkill");
        install(&data, "2.0", b"before");
        let (asked, asks) = std::sync::mpsc::channel();
        let server = Server::start(move |_, request, stream| {
            if let Err(_test_is_over) = asked.send(()) {}
            let (_, file) = new_version(stream.local_addr()?);
            send_file(stream, request, &file, "\"v1\"", None)
        });
        let (package, _) = new_version(server.door);
        let mut other = child("engine::fetch::tests::limits::dies_at_an_event")
            .env(DATA, &*data)
            .env(DOOR, server.door.to_string())
            .env(EVENT, u32::MAX.to_string())
            .stdout(process::Stdio::null())
            .spawn()
            .expect("run the other process");
        asks.recv_timeout(Duration::from_secs(60))
            .expect("the first request came within 60 seconds");
        thread::sleep(Duration::from_micros(delay * 400));
        other.kill().expect("kill the other process");
        other.wait().expect("reap the other process");
        assert_survived(&data, &package, server.door, &format!("delay {delay}"));
    }
}

#[test]
#[ignore = "started with its variables by the two tests above"]
fn dies_at_an_event() {
    let data = PathBuf::from(variable(DATA));
    let door = variable(DOOR).parse().expect("an address");
    let mut left: u32 = variable(EVENT).parse().expect("a number");
    let (package, _) = new_version(door);
    fetch_with(
        &quick(door),
        &data,
        &package,
        Existing::Trust,
        &Cancel::default(),
        &mut |_| {
            if left == 0 {
                process::abort();
            }
            left -= 1;
        },
    )
    .expect("fetch to the end");
}

// The memory count reads `/proc`, which Linux alone has.
#[cfg(target_os = "linux")]
#[test]
fn a_gigabyte_takes_little_memory() {
    const SIZE: usize = 1 << 30;
    let data = Scratch::new("gigabyte");
    let server = Server::start(|_, _, stream| {
        head(stream, "200 OK", &format!("Content-Length: {SIZE}\r\n"))?;
        let piece = vec![0; 1 << 20];
        for _ in 0..SIZE / piece.len() {
            stream.write_all(&piece)?;
        }
        Ok(())
    });
    let mut other = child("engine::fetch::tests::limits::loads_a_gigabyte");
    other.env(DATA, &*data);
    other.env(DOOR, server.door.to_string());
    let output = output_within(&mut other, Duration::from_secs(60));
    assert!(output.status.success(), "{output:?}");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started with its variables by the test above"]
fn loads_a_gigabyte() {
    let door = variable(DOOR).parse().expect("an address");
    let package = Package {
        size: 1 << 30,
        // `head -c 1073741824 /dev/zero | sha256sum`
        sha256: "49bc20df15e412a64472421e13fe86ff1c5165e18b2afccf160d4dc19fe68a14"
            .parse()
            .expect("a SHA-256"),
        ..plain("1.0", b"", &[format!("http://{door}/zeros")])
    };
    fetch_quick(Path::new(&variable(DATA)), &package, door).expect("load a gigabyte");
    let status = fs::read_to_string("/proc/self/status").expect("this process");
    let most: u64 = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:")?.strip_suffix(" kB"))
        .expect("the most memory so far")
        .trim()
        .parse()
        .expect("a number");
    assert!(most < 100_000, "{most} kB");
}

// The small disk is a mount of its own, made with `unshare` and `mount`, which Linux alone has.
#[cfg(target_os = "linux")]
const SMALL_DISK: u64 = 8 << 20;

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_and_too_little_space_have_reasons_of_their_own() {
    let data = Scratch::new("full");
    // A mount of its own, which no other process sees and which ends with this one.
    let script = format!(
        "mount -t tmpfs -o size={SMALL_DISK} sixstar-test \"${DATA}\" && exec \"$0\" \"$@\""
    );
    let program = child("engine::fetch::tests::limits::fills_a_small_disk");
    let mut command = Command::new("unshare");
    command
        .args(["--user", "--map-root-user", "--mount", "sh", "-c", &script])
        .arg(program.get_program())
        .args(program.get_args().collect::<Vec<&OsStr>>())
        .env(DATA, &*data);
    let output = output_within(&mut command, Duration::from_secs(60));
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// What `df` says is free.
#[cfg(target_os = "linux")]
fn free(folder: &Path) -> u64 {
    let output = Command::new("df")
        .args(["--output=avail", "--block-size=1"])
        .arg(folder)
        .output()
        .expect("run df");
    let table = String::from_utf8(output.stdout).expect("text");
    let bytes = table.lines().nth(1).expect("the second line").trim();
    bytes.parse().expect("a number")
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started on a disk of its own by the test above"]
fn fills_a_small_disk() {
    let data = PathBuf::from(variable(DATA));
    assert!(free(&data) <= SMALL_DISK, "this is no small disk");
    let before = install(&data, "2.0", b"before");
    let untouched = |what: &str| {
        assert_eq!(
            tree(&before),
            expected_tree(&[("tool.bin", "644 before")]),
            "{what}"
        );
        assert_eq!(versions(&data), ["2.0"], "{what}");
    };

    // Too little space: nothing is asked for, and the missing part is exact.
    let content = noise(1 << 20);
    let server = Server::of(&content);
    let package = plain("2.0", &content, &[server.address("file")]);
    let missing_with = |package: &Package, unpacked_size| {
        let package = Package {
            unpacked_size,
            ..package.clone()
        };
        match fetch_quick(&data, &package, server.door) {
            Err(FetchError::NoSpace { missing, .. }) => missing,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(missing_with(&package, free(&data)), 1 << 20);
    let one_short = free(&data).checked_sub(1 << 20).expect("room for the file") + 1;
    assert_eq!(missing_with(&package, one_short), 1);
    assert!(missing_with(&package, u64::MAX) > u64::MAX - SMALL_DISK - 1);
    assert!(server.requests().is_empty());
    untouched("too little space");

    // The disk fills up during the download.
    let filler = data.join("filler");
    let (fills, served) = (filler.clone(), content.clone());
    let (closed, filler_closed) = std::sync::mpsc::channel();
    let server = Server::start(move |number, request, stream| {
        if number > 0 {
            return send_file(stream, request, &served, "\"v1\"", None);
        }
        head(
            stream,
            "200 OK",
            "Content-Length: 1048576\r\nETag: \"v1\"\r\n",
        )?;
        stream.write_all(&served[..1 << 19])?;
        {
            let mut filler = fs::File::create(&fills)?;
            while filler.write_all(&[0; 4096]).is_ok() {}
        }
        if closed.send(()).is_err() {
            return Ok(());
        }
        stream.write_all(&served[1 << 19..])
    });
    let package = plain("2.0", &content, &[server.address("file")]);
    let result = fetch_quick(&data, &package, server.door);
    assert!(
        matches!(result, Err(FetchError::DiskFull { .. })),
        "{result:?}"
    );
    untouched("a disk that fills up during the download");
    fs::remove_file(&filler).expect("make space again");
    // POSIX unlink(): a deleted file's space is freed only once no process has it open.
    filler_closed.recv().expect("the filler file is closed");
    // What was loaded counts as space that is not needed any more.
    let loaded = fs::metadata(data.join("tools/tool/.2.0.work/download"))
        .expect("the part")
        .len();
    assert!(loaded > 0);
    let rest = (1_u64 << 20)
        .checked_sub(loaded)
        .expect("a part no longer than the file");
    let exactly = Package {
        unpacked_size: free(&data)
            .checked_sub(rest)
            .expect("room for the rest of the file"),
        ..package
    };
    fetch_quick(&data, &exactly, server.door).expect("go on with space");
    let starts = server.starts();
    assert_eq!(
        starts,
        [0, usize::try_from(loaded).expect("a small number")]
    );

    // The disk fills up while unpacking: the archive is small, its content is not.
    fs::remove_dir_all(data.join("tools")).expect("start anew");
    install(&data, "2.0", b"before");
    let zeros = vec![0; 20 << 20].leak();
    let archive = tar_gz(&[("zeros", file(zeros, 0o644))]);
    let server = Server::of(&archive);
    let package = package_of(&archive, &server);
    let result = fetch_quick(&data, &package, server.door);
    assert!(
        matches!(result, Err(FetchError::DiskFull { .. })),
        "{result:?}"
    );
    untouched("a disk that fills up while unpacking");
    assert!(!data.join("tools/tool/.2.0.work/new").exists());
    assert!(data.join("tools/tool/.2.0.work/download").exists());
}

#[cfg(target_os = "linux")]
fn package_of(archive: &[u8], server: &Server) -> Package {
    package("2.0", Kind::TarGz, archive, &[server.address("archive")])
}

/// The bound on the other-process waits: a child that never ends is killed and named, not waited
/// for. The test drives the helper with a bound of one second, so the whole check is quick.
#[test]
fn a_child_that_never_ends_is_killed_and_named() {
    let mut other = child("engine::fetch::tests::limits::sleeps_forever");
    let started = Instant::now();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        output_within(&mut other, Duration::from_secs(1));
    }));
    match outcome {
        Err(_) => {}
        Ok(()) => panic!("a child that sleeps forever must be refused"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the refusal came after {:?}",
        started.elapsed()
    );
}

#[test]
#[ignore = "started by the test above, which kills it"]
fn sleeps_forever() {
    std::thread::sleep(Duration::from_secs(3600));
}
