//! Sees the downloads as the released program does: this crate links the library without its test
//! parts, so a way around HTTPS would show here. The other tests of `engine::fetch` are the unit
//! tests in `tests/unit/fetch/`, because their server has no HTTPS.

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::fetch::{Cancel, Existing, FetchError, Kind, Package, fetch};
use sixstar::engine::state::{DataFolder, Folders, Settings, State};

const ADDRESS: &str = "SIXSTAR_TEST_ADDRESS";
/// How long the other process may take on a loaded build machine before the test ends it.
const LIMIT: Duration = Duration::from_secs(60);

fn scratch(name: &str) -> PathBuf {
    let root =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fetch-{name}-{}", process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).expect("clear the old test folder");
    }
    fs::create_dir_all(&root).expect("create the test folder");
    root
}

/// The data folder of `root`, judged as the launcher judges it before anything is written there,
/// against a stand-in game beside it.
fn judged(root: &Path) -> (State, DataFolder) {
    let game = root.join("game");
    fs::create_dir_all(&game).expect("make the stand-in game folder");
    fs::write(game.join("game.exe"), b"MZ").expect("write the stand-in exe");
    let mut settings = Settings::default();
    settings.game_folder = Some(game.clone());
    settings.game_exe = Some(game.join("game.exe"));
    let config = root.join("config");
    settings.save(&config).expect("keep the stand-in game");
    let mut state = State::open(Folders {
        config,
        data: root.join("data"),
    })
    .expect("open the folders");
    let data = state.judge().expect("judge the data folder");
    (state, data)
}

fn fetch_from(address: &str) -> FetchError {
    let root = scratch("released");
    let (state, data) = judged(&root);
    let package = Package {
        name: "tool".to_owned(),
        version: "1.0".to_owned(),
        addresses: vec![address.to_owned()],
        size: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            .parse()
            .expect("a SHA-256"),
        kind: Kind::File {
            name: "tool.bin".to_owned(),
        },
        unpacked_size: 3,
    };
    let result = fetch(
        &data,
        &package,
        Existing::Trust,
        &Cancel::default(),
        &mut |_| {},
    );
    drop((data, state));
    fs::remove_dir_all(root).expect("remove the test folder");
    result.expect_err("an address without HTTPS")
}

/// The variable in which the unit tests hand over their server means nothing to the library.
#[test]
fn the_released_library_asks_no_server_without_https() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    listener
        .set_nonblocking(true)
        .expect("a listener that does not wait");
    let door = listener.local_addr().expect("the local address");
    let mut other = Command::new(env::current_exe().expect("this test program"))
        .args(["asks_a_server_without_https", "--exact", "--ignored"])
        .env(ADDRESS, format!("http://{door}/file"))
        .env("SIXSTAR_TEST_DOOR", door.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the other process");
    // A library that reaches the server waits for an answer that never comes.
    let started = Instant::now();
    while other
        .try_wait()
        .expect("look at the other process")
        .is_none()
    {
        let connected = listener.accept().is_ok();
        if connected || started.elapsed() > LIMIT {
            other.kill().expect("end the other process");
            let output = other.wait_with_output().expect("reap the other process");
            assert!(!connected, "it reached a server without HTTPS: {output:?}");
            panic!("it ran longer than {LIMIT:?}: {output:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = other
        .wait_with_output()
        .expect("the output of the other process");
    assert!(output.status.success(), "{output:?}");
    let asked = listener.accept().expect_err("nobody may connect");
    assert_eq!(asked.kind(), ErrorKind::WouldBlock);
}

#[test]
#[ignore = "started with its variables by the test above"]
fn asks_a_server_without_https() {
    let address = env::var(ADDRESS).expect("set by the test that starts this one");
    let error = fetch_from(&address);
    assert!(
        matches!(&error, FetchError::NotHttps { address: found } if *found == address),
        "{error:?}"
    );
}

#[test]
fn an_address_of_another_kind_is_refused() {
    for address in [
        "",
        "file",
        "file:///etc/hostname",
        "ftp://example.org/file",
        "//example.org",
    ] {
        let error = fetch_from(address);
        assert!(
            matches!(&error, FetchError::NotHttps { address: found } if found == address),
            "{address:?}: {error:?}"
        );
    }
}
