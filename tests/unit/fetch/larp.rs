//! The built-in list's larp file, parsed and mapped by the production list and setup code, then
//! fetched from loopback stand-ins for its two addresses.

use std::fs;

use crate::engine::hardware::{Card, Driver, DriverId, Kind as CardKind, Maker};
use crate::engine::list::{CardMaker, Lists};
use crate::engine::setup::Files;
#[cfg(target_os = "linux")]
use crate::engine::state::Proton;
use crate::engine::state::Sources;
use crate::engine::update::Updates;

use super::archives;
use super::server::{Server, head, send_whole};
use super::*;

fn card() -> Card {
    Card {
        name: "A graphics card".to_owned(),
        maker: Maker::Nvidia,
        kind: CardKind::Own,
        video_memory: 16 << 30,
        driver: Driver {
            id: DriverId::Other,
            name: "a driver".to_owned(),
            version: "1".to_owned(),
            number: [1, 0, 0],
        },
        missing: Vec::new(),
        full_ray_tracing: true,
        uuid: None,
    }
}

/// The larp package the production mapping builds from the parsed built-in list.
fn built_in_larp(folder: &Scratch) -> Package {
    let updates = Updates::start(
        Lists::open(folder),
        folder,
        Some(CardMaker::Nvidia),
        false,
        |_| {},
    )
    .expect("the update thread");
    let card = card();
    #[cfg(target_os = "linux")]
    let files = Files::for_start(
        &updates,
        Some(&card),
        &Proton::tested(),
        &Sources::default(),
    )
    .expect("the built-in files");
    #[cfg(windows)]
    let files =
        Files::for_start(&updates, Some(&card), &Sources::default()).expect("the built-in files");
    #[cfg(target_os = "linux")]
    let package = files.larp;
    #[cfg(windows)]
    let package = files.larp.expect("the official larp's package");
    #[cfg(target_os = "linux")]
    assert_eq!(package.name, "larp");
    #[cfg(windows)]
    assert_eq!(package.name, "larp-windows");
    assert_eq!(package.addresses.len(), 2);
    assert!(
        package
            .addresses
            .iter()
            .all(|address| crate::engine::list::is_address(address))
    );
    assert_ne!(package.addresses[0], package.addresses[1]);
    assert_eq!(package.kind, Kind::Zip);
    package
}

/// Sends the package's two addresses to the loopback server, keeping their paths and order, and
/// returns the request path of each. The served bytes are `bytes`.
fn to_loopback(package: &mut Package, server: &Server, bytes: &[u8]) -> Vec<String> {
    let paths: Vec<String> = package
        .addresses
        .iter()
        .enumerate()
        .map(|(index, address)| {
            let path = address
                .strip_prefix("https://")
                .and_then(|rest| rest.split_once('/'))
                .map(|(_, path)| path)
                .expect("an https address with a path");
            let host = if index == 0 { "mirror" } else { "github" };
            format!("/{host}/{path}")
        })
        .collect();
    package.addresses = paths
        .iter()
        .map(|path| {
            let path = path
                .strip_prefix('/')
                .expect("a path starting with a slash");
            server.address(path)
        })
        .collect();
    package.size = bytes.len() as u64;
    package.sha256 = sha256(bytes);
    package.unpacked_size = bytes.len() as u64 * 5;
    paths
}

#[test]
fn the_built_in_larp_file_falls_through_from_the_first_address_to_the_second_and_matches() {
    let list_folder = Scratch::new("larp-addresses-good");
    let mut package = built_in_larp(&list_folder);
    let bytes = archives::zip(&[("tool.bin", archives::file(b"the built-in larp", 0o644))]);
    let served = bytes.clone();
    let server = Server::start(move |_, request, stream| {
        if request.path.starts_with("/github/") {
            send_whole(stream, &served)
        } else {
            head(stream, "404 Not Found", "Content-Length: 0\r\n")
        }
    });
    let paths = to_loopback(&mut package, &server, &bytes);
    let data = Scratch::new("larp-addresses-good-data");
    let folder = fetch_quick(&data, &package, server.door).expect("the second address's file");
    assert_eq!(
        fs::read(folder.join("tool.bin")).expect("the fetched file"),
        b"the built-in larp"
    );
    let asked: Vec<String> = server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .collect();
    assert_eq!(asked, paths);
}

#[test]
fn the_built_in_larp_file_refuses_wrong_bytes_from_both_addresses() {
    let list_folder = Scratch::new("larp-addresses-wrong");
    let mut package = built_in_larp(&list_folder);
    let bytes = archives::zip(&[("tool.bin", archives::file(b"the built-in larp", 0o644))]);
    let served = vec![b'x'; bytes.len()];
    let server = Server::start(move |_, _, stream| send_whole(stream, &served));
    let paths = to_loopback(&mut package, &server, &bytes);
    let data = Scratch::new("larp-addresses-wrong-data");
    let result = fetch_quick(&data, &package, server.door);
    let last = server.address(
        paths[1]
            .strip_prefix('/')
            .expect("a path starting with a slash"),
    );
    assert!(
        matches!(&result, Err(FetchError::WrongSha256 { address, .. }) if *address == last),
        "{result:?}"
    );
    let asked: Vec<String> = server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .collect();
    assert_eq!(asked, paths);
    let leftovers: Vec<String> = fs::read_dir(data.join("tools").join(&package.name))
        .expect("the version folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| !name.starts_with('.'))
        .collect();
    assert_eq!(leftovers, Vec::<String>::new());
}

#[test]
fn the_built_in_larp_file_reports_the_last_addresss_reason_after_wrong_bytes() {
    let list_folder = Scratch::new("larp-addresses-last");
    let mut package = built_in_larp(&list_folder);
    let bytes = archives::zip(&[("tool.bin", archives::file(b"the built-in larp", 0o644))]);
    let served = vec![b'x'; bytes.len()];
    let server = Server::start(move |_, request, stream| {
        if request.path.starts_with("/github/") {
            head(stream, "503 Service Unavailable", "Content-Length: 0\r\n")
        } else {
            send_whole(stream, &served)
        }
    });
    let paths = to_loopback(&mut package, &server, &bytes);
    let data = Scratch::new("larp-addresses-last-data");
    let result = fetch_quick(&data, &package, server.door);
    let last = server.address(
        paths[1]
            .strip_prefix('/')
            .expect("a path starting with a slash"),
    );
    assert!(
        matches!(&result, Err(FetchError::Status { address, status: 503 }) if *address == last),
        "{result:?}"
    );
    let asked: Vec<String> = server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .collect();
    assert_eq!(asked, paths);
}
