//! The one mapping from the signed list to what the setup brings, driven as the window and `--play`
//! call it: the list in use, the versions the person kept and the card. The lists name files this
//! fixture serves, under addresses of a list's own form; the setup then fetches them from here.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use super::*;
use crate::engine::find::join::Joined;
use crate::engine::hardware::{Card, Driver, DriverId, Kind as CardKind, Maker};
use crate::engine::launch::{self, Desktop, Inputs, Outcome};
use crate::engine::list::{self, CardMaker, List, Lists, System};
use crate::engine::state::{self, SourcePart, Sources};
use crate::engine::update::{self, Before, Updates, Use};
use crate::engine::watch::Verdict;

/// The text of the list the program is built with.
const BUILT_IN: &str = include_str!("../../../src/engine/list/built-in.json");
/// Any well-formed key: a list read as the built-in one is not checked against it.
const KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
/// Where the lists here say their files lie; [`served`] turns it into the fixture's server.
const LISTED: &str = "https://files.example/";
/// Where the person's added addresses lie in these tests; [`served`] turns it into the server too.
const PERSONAL: &str = "https://personal.example/";
const FIRST_LARP: &str = "https://git.larpcity.xyz/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-linux-linux-FULL.zip";
const GITHUB_LARP: &str =
    "https://github.com/larpcity/larp/releases/download/v1.3.1/larp-v1.3.1-linux-linux-FULL.zip";

pub(super) fn card(maker: Maker) -> Card {
    Card {
        name: "A card".to_owned(),
        maker,
        kind: CardKind::Own,
        video_memory: 8 << 30,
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

/// The update thread over `text` as the list in use, asking no host.
pub(super) fn updates(folder: &Path, text: &str, maker: Option<CardMaker>) -> Updates {
    let lists = Lists::open_from(folder, KEY, text).expect("a list the launcher takes");
    Updates::start(lists, folder, maker, false, |_| {}).expect("the update thread")
}

fn package(
    name: &str,
    version: &str,
    addresses: &[&str],
    size: u64,
    sha256: &str,
    kind: Kind,
    unpacked_size: u64,
) -> Package {
    Package {
        name: name.to_owned(),
        version: version.to_owned(),
        addresses: addresses
            .iter()
            .map(|&address| address.to_owned())
            .collect(),
        size,
        sha256: sha256.parse().expect("a SHA-256"),
        kind,
        unpacked_size,
    }
}

/// The files of the first list, as measured from their makers' addresses on 2026-12-13, each
/// unpacked size five times its download, the cabinet's that of its member.
#[test]
fn signed_list_gives_setup_the_files_it_names() {
    let folder = Scratch::new("files-built-in");
    let files = Files::for_start(
        &updates(&folder.0, BUILT_IN, None),
        Some(&card(Maker::Amd)),
        &state::Proton::tested(),
        &Sources::default(),
    )
    .expect("the files");
    assert_eq!(
        files.larp,
        package(
            "larp",
            "v1.3.1",
            &[FIRST_LARP, GITHUB_LARP],
            134_542_175,
            "f290cb841ea9287383e3ba559795ff3d44477ae27f0ca99d64f7c9e738be999e",
            Kind::Zip,
            672_710_875,
        )
    );
    assert_eq!(
        files.proton,
        Proton::Download(package(
            "proton",
            "GE-Proton11-19",
            &[
                "https://github.com/GloriousEggroll/proton-ge-custom/releases/download/GE-Proton11-19/GE-Proton11-19-x86_64.tar.gz"
            ],
            599_002_993,
            "84f8a906b3bf0597489050ddc709f205ba13668debeb412e26c921675b877f9f",
            Kind::TarGz,
            2_995_014_965,
        ))
    );
    assert_eq!(
        files.umu,
        package(
            "umu",
            "1.4.4",
            &[
                "https://github.com/Open-Wine-Components/umu-launcher/releases/download/1.4.4/umu-launcher-1.4.4-zipapp.tar"
            ],
            430_080,
            "eb590691841f7fad3fc3ad8fd5db4ccb87849fe7948e62b28ece7a4ee48cc851",
            Kind::Tar,
            2_150_400,
        )
    );
    assert_eq!(
        files.sdl3,
        package(
            "sdl3",
            "3.4.22",
            &[
                "https://github.com/libsdl-org/SDL/releases/download/release-3.4.22/SDL3-3.4.22-win32-x64.zip",
                "https://libsdl.org/release/SDL3-3.4.22-win32-x64.zip"
            ],
            1_168_379,
            "274a51d063f1e66dc4a529af80e52e5f9de382be3f045b84f0560d76b277f417",
            Kind::Zip,
            5_841_895,
        )
    );
    assert_eq!(
        files.shader_compiler,
        package(
            "d3dcompiler",
            "47",
            &[
                "https://download.microsoft.com/download/38ab8f6d-3676-4860-ae84-3361308b9d7f/KIT_BUNDLE_WINDOWSSDK_MEDIACREATION/Installers/61d57a7a82309cd161a854a6f4619e52.cab"
            ],
            9_495_635,
            "d951f1eefc051643ed28a0ba8bee804097bb9d6e7ee309d5c1be04f8272c0486",
            Kind::CabinetMember {
                member: "fil3585cb2ea5db13cc0838f8d06b5c9679".to_owned(),
                name: "d3dcompiler_47.dll".to_owned(),
                size: 4_753_904,
                sha256: "3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914"
                    .parse()
                    .expect("a SHA-256"),
            },
            4_753_904,
        )
    );
    assert_eq!(
        files.runtime,
        package(
            "runtime",
            "1.4.4",
            &[
                "https://repo.steampowered.com/steamrt4/images/4.0.20261209.273066/SteamLinuxRuntime_4.tar.xz"
            ],
            175_324_116,
            "137c4bbb3527de425518e404b9b188c88f07886fecc29504134f29e7f28ee0ef",
            Kind::TarXz,
            876_620_580,
        )
    );
}

#[test]
fn installed_proton_is_used_where_it_lies_and_an_unknown_choice_is_refused() {
    let folder = Scratch::new("files-installed");
    let updates = updates(&folder.0, BUILT_IN, None);
    let installed = PathBuf::from("/opt/GE-Proton11-20");
    let files = Files::for_start(
        &updates,
        None,
        &state::Proton::installed(installed.clone()),
        &Sources::default(),
    )
    .expect("the files");
    assert_eq!(files.proton, Proton::Installed(installed));
    let unknown = state::Proton::Unknown {
        kind: "newer".to_owned(),
        unknown: serde_json::Map::new(),
    };
    let refused = Files::for_start(&updates, None, &unknown, &Sources::default())
        .map_err(|error| error.to_string());
    assert_eq!(
        refused,
        Err(
            "the Proton chosen in SixStar's window is of a kind this version does not know \
             (\"newer\"): choose it again there"
                .to_owned()
        )
    );
}

/// The first list gives every maker on Linux the same larp.
#[test]
fn larp_is_the_one_for_the_cards_maker_or_the_only_one_for_linux() {
    let folder = Scratch::new("files-larp");
    let larp_address = |text: &str, card: Option<&Card>| {
        Files::for_start(
            &updates(&folder.0, text, None),
            card,
            &state::Proton::tested(),
            &Sources::default(),
        )
        .map(|files| files.larp.addresses[0].clone())
        .map_err(|error| error.to_string())
    };
    let amd = card(Maker::Amd);
    let other = card(Maker::Other);
    for card in [Some(&amd), Some(&other), None] {
        assert_eq!(
            larp_address(BUILT_IN, card),
            Ok(FIRST_LARP.to_owned()),
            "{card:?}"
        );
    }
    let mut own: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    for larp in own["larp"].as_array_mut().expect("larps") {
        if larp["system"] == "linux" && larp["maker"] == "amd" {
            larp["file"]["addresses"] = json!(["https://example.org/larp-amd.zip"]);
            larp["file"]["sha256"] = "07".repeat(32).into();
        }
    }
    let own = own.to_string();
    assert_eq!(
        larp_address(&own, Some(&amd)),
        Ok("https://example.org/larp-amd.zip".to_owned())
    );
    for maker in [Maker::Nvidia, Maker::Intel] {
        assert_eq!(
            larp_address(&own, Some(&card(maker))),
            Ok(FIRST_LARP.to_owned()),
            "{maker:?}"
        );
    }
    for card in [Some(&other), None] {
        assert_eq!(
            larp_address(&own, card),
            Err("the signed list names no larp for this graphics card".to_owned()),
            "{card:?}"
        );
    }
    let mut windows: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    windows["larp"]
        .as_array_mut()
        .expect("larps")
        .retain(|larp| larp["system"] == "windows");
    assert_eq!(
        larp_address(&windows.to_string(), Some(&amd)),
        Err("the signed list names no larp for Linux".to_owned())
    );
}

/// A larp the list names at two addresses comes from the second when the first answers 404; a
/// file whose size or SHA-256 differs from the list's is refused and never put in place.
#[test]
fn a_larp_comes_from_its_next_listed_address_and_a_file_unlike_the_list_is_refused() {
    let larp_path = "/larp-v1";
    let missing = format!("{LISTED}absent-larp.zip");
    let good = format!("{LISTED}{}", &larp_path[1..]);
    let fixture = Fixture::new("larp-addresses");
    let fetched = fixture.files();
    let config = fixture.home.join(".config/sixstar");
    let amd = card(Maker::Amd);
    let tested = state::Proton::tested();
    let list = {
        let mut list = list_of(&fetched, json!([larp_entry("amd", &fetched.larp)]), 7);
        list["larp"][0]["file"]["addresses"] = json!([missing, good]);
        list.to_string()
    };
    let files = Files::for_start(
        &updates(&config, &list, Some(CardMaker::Amd)),
        Some(&amd),
        &tested,
        &Sources::default(),
    )
    .expect("the files");
    assert_eq!(files.larp.addresses, [missing, good]);
    let ready = fixture
        .prepare(
            &served(&fixture, &fetched.shader_compiler, files),
            &mut Vec::new(),
        )
        .expect("the setup from the second address");
    assert_eq!(fs::read(&ready.larp_exe).expect("read larp"), b"larp v1");
    let asked: Vec<String> = fixture
        .server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .filter(|path| path == "/absent-larp.zip" || path == larp_path)
        .collect();
    assert_eq!(asked, ["/absent-larp.zip", larp_path]);

    for case in ["size", "sha"] {
        let fixture = Fixture::new(&format!("larp-{case}"));
        let fetched = fixture.files();
        let path = format!("larp-{case}");
        let wrong_path = format!("/{path}");
        let original = fixture
            .served
            .lock()
            .expect("the served files")
            .get(larp_path)
            .cloned()
            .expect("larp's file");
        let wrong = match case {
            "size" => [original.as_slice(), b"!"].concat(),
            _ => {
                let mut wrong = original;
                wrong[0] ^= 0xff;
                wrong
            }
        };
        fixture
            .served
            .lock()
            .expect("the served files")
            .insert(wrong_path.clone(), wrong);
        let config = fixture.home.join(".config/sixstar");
        let list = {
            let mut list = list_of(&fetched, json!([larp_entry("amd", &fetched.larp)]), 7);
            list["larp"][0]["file"]["addresses"] = json!([
                format!("{LISTED}absent-larp.zip"),
                format!("{LISTED}{path}"),
            ]);
            list.to_string()
        };
        let files = Files::for_start(
            &updates(&config, &list, Some(CardMaker::Amd)),
            Some(&amd),
            &tested,
            &Sources::default(),
        )
        .expect("the files");
        let result = fixture.prepare(
            &served(&fixture, &fetched.shader_compiler, files),
            &mut Vec::new(),
        );
        match (case, &result) {
            (
                "size",
                Err(SetupError::Fetch {
                    part: Part::Larp,
                    source: FetchError::WrongSize { .. },
                    ..
                }),
            )
            | (
                "sha",
                Err(SetupError::Fetch {
                    part: Part::Larp,
                    source: FetchError::WrongSha256 { .. },
                    ..
                }),
            ) => {}
            _ => panic!("{case}: {result:?}"),
        }
        assert!(
            !fixture.data.join("tools/larp/v1").exists(),
            "{case}: a file unlike the list was put in place"
        );
        let asked: Vec<String> = fixture
            .server
            .requests()
            .into_iter()
            .map(|request| request.path)
            .filter(|path| path == "/absent-larp.zip" || *path == wrong_path)
            .collect();
        assert_eq!(asked, ["/absent-larp.zip", wrong_path.as_str()]);
    }
}

fn prefixed(personal: &[String], listed: &[String]) -> Vec<String> {
    let mut addresses = personal.to_vec();
    addresses.extend(listed.iter().cloned());
    addresses
}

#[test]
fn a_persons_addresses_come_first_for_each_part_and_never_in_another_part() {
    let fixture = Fixture::new("personal-parts");
    let fetched = fixture.files();
    let nvidia = fixture.larp("v1-nvidia");
    let larps = json!([
        larp_entry("amd", &fetched.larp),
        larp_entry("nvidia", &nvidia)
    ]);
    let text = list_of(&fetched, larps, 7).to_string();
    let config = fixture.home.join(".config/sixstar");
    let amd = card(Maker::Amd);
    let nvidia_card = card(Maker::Nvidia);
    let tested = state::Proton::tested();
    let mut sources = Sources::default();
    for (part, name) in [
        (SourcePart::Larp, "larp-one.zip"),
        (SourcePart::Proton, "proton.tar.gz"),
        (SourcePart::Umu, "umu.tar"),
        (SourcePart::Runtime, "runtime.tar.xz"),
        (SourcePart::Sdl3, "sdl3.zip"),
        (SourcePart::D3dCompiler, "compiler.cab"),
    ] {
        sources
            .add_address(part, &format!("{PERSONAL}{name}"))
            .expect("an address");
    }
    sources
        .add_address(SourcePart::Larp, &format!("{PERSONAL}larp-two.zip"))
        .expect("a second larp address");

    let plain = Files::for_start(
        &updates(&config, &text, None),
        Some(&amd),
        &tested,
        &Sources::default(),
    )
    .expect("the plain files");
    let files = Files::for_start(
        &updates(&config, &text, None),
        Some(&amd),
        &tested,
        &sources,
    )
    .expect("the files with personal addresses");
    assert_eq!(
        files.larp.addresses,
        prefixed(
            &[
                format!("{PERSONAL}larp-one.zip"),
                format!("{PERSONAL}larp-two.zip")
            ],
            &plain.larp.addresses
        )
    );
    let Proton::Download(plain_proton) = &plain.proton else {
        unreachable!("the fixture downloads its Proton")
    };
    let Proton::Download(with_proton) = &files.proton else {
        unreachable!("the fixture downloads its Proton")
    };
    assert_eq!(
        with_proton.addresses,
        prefixed(
            &[format!("{PERSONAL}proton.tar.gz")],
            &plain_proton.addresses
        )
    );
    assert_eq!(
        files.umu,
        Package {
            addresses: prefixed(&[format!("{PERSONAL}umu.tar")], &plain.umu.addresses),
            ..plain.umu.clone()
        }
    );
    assert_eq!(
        files.runtime,
        Package {
            addresses: prefixed(
                &[format!("{PERSONAL}runtime.tar.xz")],
                &plain.runtime.addresses
            ),
            ..plain.runtime.clone()
        }
    );
    assert_eq!(
        files.sdl3,
        Package {
            addresses: prefixed(&[format!("{PERSONAL}sdl3.zip")], &plain.sdl3.addresses),
            ..plain.sdl3.clone()
        }
    );
    assert_eq!(
        files.shader_compiler,
        Package {
            addresses: prefixed(
                &[format!("{PERSONAL}compiler.cab")],
                &plain.shader_compiler.addresses
            ),
            ..plain.shader_compiler.clone()
        }
    );

    let plain_nvidia = Files::for_start(
        &updates(&config, &text, None),
        Some(&nvidia_card),
        &tested,
        &Sources::default(),
    )
    .expect("the plain files for the other card");
    let with_nvidia = Files::for_start(
        &updates(&config, &text, None),
        Some(&nvidia_card),
        &tested,
        &sources,
    )
    .expect("the files for the other card");
    assert_ne!(plain.larp.addresses, plain_nvidia.larp.addresses);
    assert_eq!(
        with_nvidia.larp.addresses,
        prefixed(
            &[
                format!("{PERSONAL}larp-one.zip"),
                format!("{PERSONAL}larp-two.zip")
            ],
            &plain_nvidia.larp.addresses
        )
    );
    assert_eq!(with_nvidia.umu, files.umu);
}

#[test]
fn a_personal_larp_address_is_used_when_the_lists_address_is_unreachable() {
    let fixture = Fixture::new("personal-larp");
    let fetched = fixture.files();
    let config = fixture.home.join(".config/sixstar");
    let amd = card(Maker::Amd);
    let tested = state::Proton::tested();
    let mut list = list_of(&fetched, json!([larp_entry("amd", &fetched.larp)]), 7);
    let unreachable = format!("{LISTED}absent-larp.zip");
    list["larp"][0]["file"]["addresses"] = json!([unreachable]);
    let list = list.to_string();
    let personal = format!("{PERSONAL}larp-v1");
    let mut sources = Sources::default();
    sources
        .add_address(SourcePart::Larp, &personal)
        .expect("an address");

    let files = Files::for_start(
        &updates(&config, &list, Some(CardMaker::Amd)),
        Some(&amd),
        &tested,
        &sources,
    )
    .expect("the files");
    assert_eq!(files.larp.addresses, [personal, unreachable]);
    let ready = fixture
        .prepare(
            &served(&fixture, &fetched.shader_compiler, files),
            &mut Vec::new(),
        )
        .expect("the personal address serves the file");
    assert_eq!(fs::read(&ready.larp_exe).expect("read larp"), b"larp v1");
    let asked: Vec<String> = fixture
        .server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .filter(|path| path == "/larp-v1" || path == "/absent-larp.zip")
        .collect();
    assert_eq!(asked, ["/larp-v1"]);
}

#[test]
fn a_bad_personal_answer_falls_through_to_the_lists_address() {
    let larp_path = "/larp-v1";
    for case in ["missing", "size", "sha"] {
        let fixture = Fixture::new(&format!("personal-bad-{case}"));
        let fetched = fixture.files();
        let config = fixture.home.join(".config/sixstar");
        let amd = card(Maker::Amd);
        let tested = state::Proton::tested();
        let original = fixture
            .served
            .lock()
            .expect("the served files")
            .get(larp_path)
            .cloned()
            .expect("larp's file");
        if case == "size" {
            fixture
                .served
                .lock()
                .expect("the served files")
                .insert("/bad-larp".to_owned(), [original.as_slice(), b"!"].concat());
        } else if case == "sha" {
            let mut wrong = original;
            wrong[0] ^= 0xff;
            fixture
                .served
                .lock()
                .expect("the served files")
                .insert("/bad-larp".to_owned(), wrong);
        }
        let good = format!("{LISTED}{}", &larp_path[1..]);
        let mut list = list_of(&fetched, json!([larp_entry("amd", &fetched.larp)]), 7);
        list["larp"][0]["file"]["addresses"] = json!([good]);
        let list = list.to_string();
        let mut sources = Sources::default();
        sources
            .add_address(SourcePart::Larp, &format!("{PERSONAL}bad-larp"))
            .expect("an address");

        let files = Files::for_start(
            &updates(&config, &list, Some(CardMaker::Amd)),
            Some(&amd),
            &tested,
            &sources,
        )
        .expect("the files");
        assert_eq!(files.larp.addresses[0], format!("{PERSONAL}bad-larp"));
        let ready = fixture
            .prepare(
                &served(&fixture, &fetched.shader_compiler, files),
                &mut Vec::new(),
            )
            .unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(fs::read(&ready.larp_exe).expect("read larp"), b"larp v1");
        let asked: Vec<String> = fixture
            .server
            .requests()
            .into_iter()
            .map(|request| request.path)
            .filter(|path| path == "/bad-larp" || path == larp_path)
            .collect();
        let bad = asked.iter().position(|path| path == "/bad-larp");
        let good = asked.iter().position(|path| path == larp_path);
        assert!(bad.is_some(), "{case}: {asked:?}");
        assert!(good.is_some(), "{case}: {asked:?}");
        assert!(bad < good, "{case}: {asked:?}");
    }
}

#[test]
fn two_personal_addresses_are_tried_in_order_before_the_lists() {
    let fixture = Fixture::new("personal-two");
    let fetched = fixture.files();
    let config = fixture.home.join(".config/sixstar");
    let amd = card(Maker::Amd);
    let tested = state::Proton::tested();
    let unreachable = format!("{LISTED}absent-larp.zip");
    let mut list = list_of(&fetched, json!([larp_entry("amd", &fetched.larp)]), 7);
    list["larp"][0]["file"]["addresses"] = json!([unreachable]);
    let list = list.to_string();
    let mut sources = Sources::default();
    sources
        .add_address(SourcePart::Larp, &format!("{PERSONAL}absent-personal.zip"))
        .expect("an address");
    sources
        .add_address(SourcePart::Larp, &format!("{PERSONAL}larp-v1"))
        .expect("a second address");
    let files = Files::for_start(
        &updates(&config, &list, Some(CardMaker::Amd)),
        Some(&amd),
        &tested,
        &sources,
    )
    .expect("the files");
    assert_eq!(
        files.larp.addresses,
        [
            format!("{PERSONAL}absent-personal.zip"),
            format!("{PERSONAL}larp-v1"),
            unreachable
        ]
    );
    let ready = fixture
        .prepare(
            &served(&fixture, &fetched.shader_compiler, files),
            &mut Vec::new(),
        )
        .expect("the second personal address serves the file");
    assert_eq!(fs::read(&ready.larp_exe).expect("read larp"), b"larp v1");
    let asked: Vec<String> = fixture
        .server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .filter(|path| {
            path == "/absent-personal.zip" || path == "/larp-v1" || path == "/absent-larp.zip"
        })
        .collect();
    assert_eq!(asked, ["/absent-personal.zip", "/larp-v1"]);
}

#[test]
fn all_addresses_failing_reports_the_last_address() {
    let fixture = Fixture::new("personal-all-fail");
    let fetched = fixture.files();
    let config = fixture.home.join(".config/sixstar");
    let amd = card(Maker::Amd);
    let tested = state::Proton::tested();
    let mut list = list_of(&fetched, json!([larp_entry("amd", &fetched.larp)]), 7);
    list["larp"][0]["file"]["addresses"] = json!([format!("{LISTED}absent-larp.zip")]);
    let list = list.to_string();
    let mut sources = Sources::default();
    sources
        .add_address(SourcePart::Larp, &format!("{PERSONAL}absent-personal.zip"))
        .expect("an address");
    let files = Files::for_start(
        &updates(&config, &list, Some(CardMaker::Amd)),
        Some(&amd),
        &tested,
        &sources,
    )
    .expect("the files");

    let result = fixture.prepare(
        &served(&fixture, &fetched.shader_compiler, files),
        &mut Vec::new(),
    );
    let last = fixture.server.address("absent-larp.zip");
    assert!(
        matches!(
            &result,
            Err(SetupError::Fetch {
                part: Part::Larp,
                source: FetchError::Status { address, status: 404 },
                ..
            }) if address == &last
        ),
        "{result:?}"
    );
    assert!(!fixture.data.join("tools/larp/v1").exists());
}

#[test]
fn a_malformed_stored_address_is_not_passed_to_the_download() {
    let fixture = Fixture::new("personal-malformed");
    let fetched = fixture.files();
    let config = fixture.home.join(".config/sixstar");
    let amd = card(Maker::Amd);
    let tested = state::Proton::tested();
    let settings = json!({
        "version": 2,
        "sources": {
            "larp": [
                "http://bad.example/larp.zip",
                "https://user@bad.example/larp.zip",
                "https://bad.example"
            ],
            "proton": ["ftp://bad.example/proton"]
        }
    });
    fs::write(config.join("settings.json"), settings.to_string()).expect("write the settings");
    let loaded = state::Settings::load(&config);
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    let list = list_of(&fetched, json!([larp_entry("amd", &fetched.larp)]), 7).to_string();
    let plain = Files::for_start(
        &updates(&config, &list, None),
        Some(&amd),
        &tested,
        &Sources::default(),
    )
    .expect("the plain files");
    let files = Files::for_start(
        &updates(&config, &list, None),
        Some(&amd),
        &tested,
        &loaded.settings.sources,
    )
    .expect("the files");
    assert_eq!(files, plain);
    let ready = fixture
        .prepare(
            &served(&fixture, &fetched.shader_compiler, files),
            &mut Vec::new(),
        )
        .expect("the official address still serves the file");
    assert_eq!(fs::read(&ready.larp_exe).expect("read larp"), b"larp v1");
}

/// What the start uses of `list` before anything was kept.
fn kept(list: &List) -> Use {
    Use {
        larp: list::Larp::for_card(&list.larp, System::Linux, None).cloned(),
        proton: list.proton.clone(),
        before: Before::default(),
    }
}

#[test]
fn list_whose_files_this_launcher_cannot_take_is_refused_with_the_file() {
    let folder = Scratch::new("files-refused");
    let built_in = Lists::open_from(&folder.0, KEY, BUILT_IN)
        .expect("the built-in list")
        .current()
        .clone();
    let refused = |change: fn(&mut List)| {
        let mut list = built_in.clone();
        change(&mut list);
        Files::from_list(
            &list,
            &kept(&list),
            &state::Proton::tested(),
            &Sources::default(),
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
    };
    assert_eq!(
        refused(|list| list.umu.files.truncate(1)),
        Err("the signed list names no runtime for umu".to_owned())
    );
    assert_eq!(
        refused(|list| list.d3dcompiler.files[0].sha256 = [1; 32]),
        Err(
            "the signed list names a file for the shader compiler 47 that this launcher \
             cannot take the compiler out of"
                .to_owned()
        )
    );
    assert_eq!(
        refused(|list| list.d3dcompiler.files[0].kind = list::Kind::Zip),
        Err(
            "the signed list names a file for the shader compiler 47 that this launcher \
             cannot take the compiler out of"
                .to_owned()
        )
    );
    assert_eq!(
        refused(|list| list.sdl3.files[0].kind = list::Kind::Plain),
        Err(
            "the signed list gives sdl3 3.4.22 as a single file, where this launcher needs \
             an archive"
                .to_owned()
        )
    );
    assert_eq!(
        refused(|list| list.proton.files.clear()),
        Err("the signed list names no file of version GE-Proton11-19".to_owned())
    );
}

/// The list's entry for a file the fixture serves.
fn listed(served: &Package) -> Value {
    let (_, path) = served.addresses[0]
        .rsplit_once('/')
        .expect("an address with a path");
    let kind = match &served.kind {
        Kind::Zip => "zip",
        Kind::Tar => "tar",
        Kind::TarGz => "tar.gz",
        Kind::TarXz => "tar.xz",
        Kind::TarZst => "tar.zst",
        Kind::File { .. } | Kind::CabinetMember { .. } => "plain",
    };
    json!({
        "addresses": [format!("{LISTED}{path}")],
        "size": served.size,
        "sha256": served.sha256.to_string(),
        "kind": kind,
    })
}

/// What the mapping makes of a served archive the list names as `name` in `version`: the list's
/// address, and five times the download as the space it takes unpacked.
fn mapped(name: &str, version: &str, served: &Package) -> Package {
    let (_, path) = served.addresses[0]
        .rsplit_once('/')
        .expect("an address with a path");
    Package {
        name: name.to_owned(),
        version: version.to_owned(),
        addresses: vec![format!("{LISTED}{path}")],
        size: served.size,
        sha256: served.sha256,
        kind: served.kind.clone(),
        unpacked_size: served.size * 5,
    }
}

fn larp_entry(maker: &str, served: &Package) -> Value {
    json!({
        "system": "linux",
        "maker": maker,
        "version": served.version,
        "file": listed(served),
        "shaders_compile_again": "full",
        "test_build": false,
    })
}

/// The built-in list with `larps` and the fixture's Proton, umu with its runtime and SDL3 in place
/// of its own. Its cabinet stays: no test has Microsoft's bytes.
fn list_of(fetched: &Files, larps: Value, serial: u64) -> Value {
    let Proton::Download(proton) = &fetched.proton else {
        unreachable!("the fixture downloads its Proton")
    };
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["serial"] = serial.into();
    list["larp"] = larps;
    list["proton"] = json!({ "version": proton.version, "files": [listed(proton)] });
    list["umu"] = json!({
        "version": fetched.umu.version,
        "files": [listed(&fetched.umu), listed(&fetched.runtime)],
    });
    list["sdl3"] = json!({ "version": fetched.sdl3.version, "files": [listed(&fetched.sdl3)] });
    list
}

/// `files` as the fixture serves them: its addresses in place of the list's, and its own shader
/// compiler in place of Microsoft's cabinet. Neither is part of what makes a version complete.
fn served(fixture: &Fixture, compiler: &Package, mut files: Files) -> Files {
    let door = fixture.server.address("");
    let serve = |package: &mut Package| {
        for address in &mut package.addresses {
            *address = address
                .replacen(LISTED, &door, 1)
                .replacen(PERSONAL, &door, 1);
        }
    };
    serve(&mut files.larp);
    if let Proton::Download(proton) = &mut files.proton {
        serve(proton);
    }
    serve(&mut files.umu);
    serve(&mut files.sdl3);
    serve(&mut files.runtime);
    files.shader_compiler = compiler.clone();
    files
}

/// Each part of the plan a call reported first, with the bytes still to download for it.
fn planned(events: &[Event]) -> Vec<(Part, u64)> {
    let Some(Event::Plan(plan)) = events.first() else {
        panic!("no plan first: {events:?}");
    };
    plan.iter().map(|part| (part.part, part.download)).collect()
}

const NOTHING_TO_DOWNLOAD: [(Part, u64); 7] = [
    (Part::Larp, 0),
    (Part::Proton, 0),
    (Part::Umu, 0),
    (Part::ControllerSupport, 0),
    (Part::ShaderCompiler, 0),
    (Part::ProtonRuntime, 0),
    (Part::WindowsFolder, 0),
];

/// The window gets ready with the card its check found, through an update thread started before
/// the card was known; `--play` gives its thread the card's maker. The list's larps differ by
/// maker. Whichever got the data folder ready, the other finds it complete: no download, no request,
/// the same folders, and umu's runtime under one name, umu's version.
#[test]
fn what_the_window_gets_ready_play_finds_complete_and_the_other_way_round() {
    for window_first in [true, false] {
        let fixture = Fixture::new(if window_first {
            "mapped-window"
        } else {
            "mapped-play"
        });
        let fetched = fixture.files();
        let nvidia = fixture.larp("v1-nvidia");
        let larps = json!([
            larp_entry("amd", &fetched.larp),
            larp_entry("nvidia", &nvidia)
        ]);
        let text = list_of(&fetched, larps, 7).to_string();
        let config = fixture.home.join(".config/sixstar");
        let amd = card(Maker::Amd);
        let tested = state::Proton::tested();
        let window = || {
            Files::for_start(
                &updates(&config, &text, None),
                Some(&amd),
                &tested,
                &Sources::default(),
            )
            .expect("the window's files")
        };
        let play = || {
            Files::for_start(
                &updates(&config, &text, Some(CardMaker::Amd)),
                Some(&amd),
                &tested,
                &Sources::default(),
            )
            .expect("the files of --play")
        };
        let (first, second) = if window_first {
            (window(), play())
        } else {
            (play(), window())
        };
        assert_eq!(first.larp, mapped("larp", "v1", &fetched.larp));
        assert_eq!(first.runtime, mapped("runtime", "1.4.4", &fetched.runtime));
        let ready = fixture
            .prepare(
                &served(&fixture, &fetched.shader_compiler, first),
                &mut Vec::new(),
            )
            .expect("the setup");

        let requests = fixture.server.requests().len();
        let mut events = Vec::new();
        let again = fixture
            .prepare(
                &served(&fixture, &fetched.shader_compiler, second),
                &mut events,
            )
            .expect("the check of the other");
        assert_eq!(planned(&events), NOTHING_TO_DOWNLOAD, "{window_first}");
        assert_eq!(fixture.server.requests().len(), requests, "{window_first}");
        assert_eq!(again, ready, "{window_first}");
        // Beside each version lies the lock file of the fetch that made it.
        let runtimes: Vec<String> = fs::read_dir(fixture.data.join("tools/runtime"))
            .expect("the runtime's folder")
            .map(|entry| entry.expect("an entry"))
            .filter(|entry| entry.file_type().expect("its kind").is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(runtimes, ["1.4.4"], "{window_first}");
    }
}

/// A key pair without a password, made by the real `minisign`, which has to be installed.
pub(crate) struct Key {
    folder: Scratch,
    pub(crate) public: String,
}

impl Key {
    pub(crate) fn new(name: &str) -> Self {
        let folder = Scratch::new(name);
        minisign(
            &folder.0,
            &["-G", "-E", "-W", "-p", "key.pub", "-s", "key.sec"],
        );
        let file = fs::read_to_string(folder.0.join("key.pub")).expect("the public key");
        let public = file.lines().nth(1).expect("the key's line").to_owned();
        Self { folder, public }
    }

    pub(crate) fn sign(&self, list: &[u8]) -> Vec<u8> {
        fs::write(self.folder.0.join("sixstar.json"), list).expect("write the list");
        minisign(
            &self.folder.0,
            &["-S", "-W", "-s", "key.sec", "-m", "sixstar.json"],
        );
        fs::read(self.folder.0.join("sixstar.json.minisig")).expect("the signature")
    }
}

/// Runs the tool with the folder as its home, so that it never sees the real one.
fn minisign(folder: &Path, arguments: &[&str]) {
    let output = Command::new("minisign")
        .args(arguments)
        .current_dir(folder)
        .env("HOME", folder)
        .stdin(Stdio::null())
        .output()
        .expect("these tests need the program minisign");
    assert!(
        output.status.success(),
        "minisign {arguments:?}: {output:?}"
    );
}

/// Plays the game once for the person on `ready`, through the same start the window and `--play`
/// use: the versions of `updates` it started are recorded, when the config folder lets it.
fn play_once(fixture: &Fixture, ready: &Ready, amd: &Card, updates: &Updates) -> Outcome {
    let joined = Joined {
        folder: fixture.data.join("game/joined"),
        exe: fixture.data.join("game/joined/game.exe"),
        read_only: Vec::new(),
        kept: Vec::new(),
    };
    fs::create_dir_all(&joined.folder).expect("make the joined folder");
    fs::write(&joined.exe, "MZ").expect("write the game's exe");
    fs::write(ready.proton.join("behaviour"), "quiet").expect("make the stand-in umu end quietly");
    let mut settings = state::Settings::default();
    settings.sandbox_off = true;
    let log = fixture.data.join("logs/sixstar-run-play.log");
    let plan = launch::plan(&Inputs {
        settings: &settings,
        card: Some(amd),
        preset: &[],
        ready,
        game: &joined,
        data_folder: &fixture.data,
        log: &log,
        wayland: None,
        processors: 12,
        build: None,
    })
    .expect("a start");
    let desktop = Desktop {
        host: Host {
            person_home: fixture.home.clone(),
            config: fixture.home.join(".config/sixstar"),
        },
        environment: BTreeMap::from([
            (
                OsString::from("HOME"),
                fixture.home.clone().into_os_string(),
            ),
            (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
        ]),
        session_bus: None,
    };
    plan.start_for_person(&desktop, |_| {}, updates, false)
        .expect("the start")
        .wait()
}

/// A person played with the larp and Proton of one list. A newer list in use names others: the
/// start keeps theirs with nothing to download until they say yes to the new larp, which is then
/// what the setup brings. A person with nothing installed and nothing kept gets the list's own.
#[test]
fn the_versions_the_person_has_stay_until_they_say_yes() {
    let fixture = Fixture::new("kept");
    let key = Key::new("kept-key");
    let fetched = fixture.files();
    let config = fixture.home.join(".config/sixstar");
    let old = list_of(&fetched, json!([larp_entry("amd", &fetched.larp)]), 7).to_string();
    let new_larp = fixture.larp("v2");
    let new_proton = fixture.proton("GE-Proton2");
    let mut new = list_of(&fetched, json!([larp_entry("amd", &new_larp)]), 8);
    new["proton"] = json!({ "version": "GE-Proton2", "files": [listed(&new_proton)] });
    let new = new.to_string();
    let signature = key.sign(new.as_bytes());
    let start = |folder: &Path, with_new: bool| {
        let mut lists = Lists::open_from(folder, &key.public, &old).expect("the old list");
        if with_new {
            lists
                .accept(new.as_bytes(), &signature)
                .expect("the newer list");
        }
        Updates::start(lists, folder, Some(CardMaker::Amd), false, |_| {})
            .expect("the update thread")
    };
    let amd = card(Maker::Amd);
    let tested = state::Proton::tested();

    let first = start(&config, false);
    let played = Files::for_start(&first, Some(&amd), &tested, &Sources::default())
        .expect("the files played");
    let ready = fixture
        .prepare(
            &served(&fixture, &fetched.shader_compiler, played.clone()),
            &mut Vec::new(),
        )
        .expect("the setup");
    // The person plays once through the same start the window and --play use, which records the
    // versions it started: the test makes no record of its own.
    assert_eq!(
        play_once(&fixture, &ready, &amd, &first).ending.verdict,
        Verdict::Ended
    );
    drop(first);

    let later = start(&config, true);
    assert_eq!(later.with_lists(|lists| lists.current().serial), 8);
    let kept =
        Files::for_start(&later, Some(&amd), &tested, &Sources::default()).expect("the files kept");
    assert_eq!(kept, played);
    let requests = fixture.server.requests().len();
    let mut events = Vec::new();
    fixture
        .prepare(
            &served(&fixture, &fetched.shader_compiler, kept),
            &mut events,
        )
        .expect("the check");
    assert_eq!(planned(&events), NOTHING_TO_DOWNLOAD);
    assert_eq!(fixture.server.requests().len(), requests);

    later.say_yes(update::Part::Larp).expect("the yes is kept");
    let yes = Files::for_start(&later, Some(&amd), &tested, &Sources::default())
        .expect("the files after the yes");
    assert_eq!(
        yes,
        Files {
            larp: mapped("larp", "v2", &new_larp),
            ..played.clone()
        }
    );
    let mut events = Vec::new();
    fixture
        .prepare(
            &served(&fixture, &fetched.shader_compiler, yes),
            &mut events,
        )
        .expect("the setup of the new larp");
    let mut missing = NOTHING_TO_DOWNLOAD.to_vec();
    missing[0] = (Part::Larp, new_larp.size);
    assert_eq!(planned(&events), missing);

    let newest = Files {
        larp: mapped("larp", "v2", &new_larp),
        proton: Proton::Download(mapped("proton", "GE-Proton2", &new_proton)),
        ..played
    };
    later
        .say_yes(update::Part::Proton)
        .expect("the yes is kept");
    assert_eq!(
        Files::for_start(&later, Some(&amd), &tested, &Sources::default())
            .expect("the files after both yeses"),
        newest
    );

    let fresh = fixture.scratch.0.join("fresh-config");
    fs::create_dir_all(&fresh).expect("make a config folder");
    let nothing = Files::for_start(
        &start(&fresh, true),
        Some(&amd),
        &tested,
        &Sources::default(),
    )
    .expect("the files of a first start");
    assert_eq!(nothing, newest);
}

/// A config folder that cannot keep the record does not stop the game from starting: the list in
/// use names the next start's versions again.
#[test]
fn a_start_whose_versions_cannot_be_kept_still_starts() {
    let fixture = Fixture::new("not-kept");
    let fetched = fixture.files();
    let config = fixture.home.join(".config/sixstar");
    let old = list_of(&fetched, json!([larp_entry("amd", &fetched.larp)]), 7).to_string();
    let first = updates(&config, &old, Some(CardMaker::Amd));
    let amd = card(Maker::Amd);
    let tested = state::Proton::tested();
    let played = Files::for_start(&first, Some(&amd), &tested, &Sources::default())
        .expect("the files played");
    let ready = fixture
        .prepare(
            &served(&fixture, &fetched.shader_compiler, played),
            &mut Vec::new(),
        )
        .expect("the setup");
    fs::set_permissions(&config, fs::Permissions::from_mode(0o500))
        .expect("keep the config folder from writing");
    let outcome = play_once(&fixture, &ready, &amd, &first);
    fs::set_permissions(&config, fs::Permissions::from_mode(0o700))
        .expect("let the config folder be written again");
    assert_eq!(outcome.ending.verdict, Verdict::Ended);
    assert!(!config.join("updates.json").exists());
}

const FAST_FILES: &str =
    "tools/maker-0270732ba77ca4a202e5daac5bd19ea4ae7449cf14b1b4b311094939890f0e8d/v1/files";

/// No chosen build leaves larp's official files as they are; a chosen build takes
/// larp's place only where the list in use names it and its version in use is whole, and is
/// refused by its name otherwise, never swapped for another.
#[test]
fn a_chosen_build_takes_larps_place_only_where_it_is_installed() {
    use crate::engine::builds::{self, Release};
    use crate::engine::fetch::{Archive, Conduct};
    use crate::engine::test_server::Server;

    let folder = Scratch::new("files-chosen-build");
    let data = folder.0.join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["builds"] = json!([{
        "id": "fast",
        "name": "Fast",
        "line": "A build of the test's own.",
        "repository": "https://forge.example/maker/fast",
        "executable": "bin/run.exe",
        "systems": ["linux"],
    }]);
    let updates = updates(&folder.0, &list.to_string(), Some(CardMaker::Nvidia));
    let nvidia = card(Maker::Nvidia);
    let official = Files::for_start(
        &updates,
        Some(&nvidia),
        &state::Proton::tested(),
        &Sources::default(),
    )
    .expect("larp's files");
    assert_eq!(official.build, None);

    let choose = |id: Option<&str>| {
        let mut settings = state::Settings::default();
        settings.build = id.map(str::to_owned);
        let source = updates.with_lists(|lists| builds::Source::of(&lists.current().builds[0]));
        settings.warned_sources.insert("fast".into(), source);
        official
            .clone()
            .choose_build(&updates, &data, Some(&nvidia), &settings)
    };
    assert_eq!(choose(None), Ok(official.clone()));
    assert_eq!(
        choose(Some("fast")),
        Err(FilesError::BuildNotInstalled {
            id: "fast".to_owned(),
            name: Some("Fast".to_owned()),
        })
    );
    assert_eq!(
        choose(Some("gone")),
        Err(FilesError::BuildNotInstalled {
            id: "gone".to_owned(),
            name: None,
        })
    );

    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    archive
        .start_file("bin/run.exe", zip::write::SimpleFileOptions::default())
        .expect("pack the executable");
    archive.write_all(b"run").expect("write the executable");
    let archive = archive.finish().expect("end the archive").into_inner();
    let server = Server::of(&archive);
    let build = updates.with_lists(|lists| lists.current().builds[0].clone());
    let release = Release {
        version: "v1".to_owned(),
        published: 100,
        fraction: String::new(),
        asset: "fast.zip".to_owned(),
        size: archive.len() as u64,
        source: builds::Source::of(&build).key(),
        download: crate::engine::fetch::Download::Single(server.address("fast.zip")),
        sums: None,
        archive: Archive::Zip,
    };
    builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &release,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install Fast");
    let chosen = choose(Some("fast")).expect("Fast in larp's place");
    assert_eq!(
        chosen,
        Files {
            build: Some(builds::Installed {
                source: release.source,
                sha256: sha256(&archive),
                fraction: String::new(),
                id: "fast".to_owned(),
                version: "v1".to_owned(),
                published: 100,
                root: data.join(FAST_FILES),
                executable: PathBuf::from("bin/run.exe"),
                damaged: false,
                rules: crate::engine::list::Rules::default(),
                direct3d: None,
                engine: crate::engine::list::Engine::Larp,
            }),
            ..official.clone()
        }
    );
    assert_eq!(
        chosen
            .clone()
            .choose_build(&updates, &data, Some(&nvidia), &state::Settings::default(),),
        Ok(official.clone())
    );
    // What the first Play downloads: the shared parts, without larp's release.
    let Proton::Download(proton) = &official.proton else {
        unreachable!("the list's Proton is downloaded")
    };
    assert_eq!(
        still_to_download(&data, &chosen),
        proton.size
            + official.umu.size
            + official.sdl3.size
            + official.shader_compiler.size
            + official.runtime.size
    );

    // Its files gone from the disk, it is refused again.
    fs::remove_dir_all(data.join(FAST_FILES)).expect("remove Fast's files");
    assert_eq!(
        choose(Some("fast")),
        Err(FilesError::BuildNotInstalled {
            id: "fast".to_owned(),
            name: Some("Fast".to_owned()),
        })
    );
}

/// A file of an installed build that is gone or of another size than its record says stops the
/// start before Play, names the build and asks for an install on the Builds page; a file whose
/// bytes changed without its size does not, and installing again repairs the build.
#[test]
fn a_build_missing_a_file_or_with_another_size_is_refused_and_installs_again() {
    use crate::engine::builds::{self, Release};
    use crate::engine::fetch::{Archive, Conduct};
    use crate::engine::test_server::Server;

    let folder = Scratch::new("files-build-incomplete");
    let data = folder.0.join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["builds"] = json!([{
        "id": "fast",
        "name": "Fast",
        "line": "A build of the test's own.",
        "repository": "https://forge.example/maker/fast",
        "executable": "bin/run.exe",
        "systems": ["linux"],
    }]);
    let updates = updates(&folder.0, &list.to_string(), None);
    let mut settings = state::Settings::default();
    let build = updates.with_lists(|lists| lists.current().builds[0].clone());
    settings.build = Some("fast".to_owned());
    settings
        .warned_sources
        .insert("fast".into(), builds::Source::of(&build));
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("bin/run.exe", b"run".as_slice()),
        ("lib/core.dll", b"dll!".as_slice()),
        ("lib/libx.so", b"soso".as_slice()),
        ("lib/mod.asi", b"asii".as_slice()),
        ("lib/UPPER.DLL", b"up!?".as_slice()),
        ("settings.ini", b"vol=1".as_slice()),
        ("readme.txt", b"text".as_slice()),
        ("data/pack.bin", b"pack".as_slice()),
    ] {
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .expect("pack a file");
        archive.write_all(bytes).expect("write the file");
    }
    let archive = archive.finish().expect("end the archive").into_inner();
    let server = Server::of(&archive);
    let release = Release {
        version: "v1".to_owned(),
        published: 100,
        fraction: String::new(),
        asset: "fast.zip".to_owned(),
        size: archive.len() as u64,
        source: builds::Source::of(&build).key(),
        download: crate::engine::fetch::Download::Single(server.address("fast.zip")),
        sums: None,
        archive: Archive::Zip,
    };
    let install = || {
        builds::install_with(
            &Conduct::through(server.door),
            &data,
            &build,
            &release,
            &Cancel::default(),
            &mut |_| {},
        )
    };
    let refused_and_repaired = |what: &str| {
        let installed = builds::installed(&data, &build)
            .unwrap_or_else(|| panic!("{what}: Fast is still installed"));
        assert!(installed.damaged, "{what}: the install is damaged");
        assert_eq!(
            builds::installed_state(&data, &build)
                .ok()
                .flatten()
                .map(|i| i.damaged),
            Some(true),
            "{what}"
        );
        assert_eq!(
            Files::for_start_chosen(&updates, None, &settings, &data),
            Err(FilesError::BuildIncomplete {
                name: "Fast".to_owned(),
            }),
            "{what}"
        );
        assert_eq!(
            builds::offer(&release, Some(&installed)),
            Some(builds::Offer {
                version: "v1".to_owned(),
                size: release.size,
                changed: false,
            }),
            "{what}: a fresh install repairs it"
        );
        install().expect("install it again");
        let repaired = builds::installed(&data, &build).expect("Fast is installed again");
        assert!(!repaired.damaged, "{what}: whole again");
        assert!(
            Files::for_start_chosen(&updates, None, &settings, &data).is_ok(),
            "{what}: repaired"
        );
    };
    install().expect("install Fast");
    let chosen = Files::for_start_chosen(&updates, None, &settings, &data).expect("Fast starts");
    assert_eq!(
        chosen.build.as_ref().map(|found| found.version.as_str()),
        Some("v1")
    );
    let installed = builds::installed(&data, &build).expect("Fast is installed");
    assert!(!installed.damaged);
    let pack = installed.root.join("data/pack.bin");
    assert_eq!(fs::read(&pack).expect("the packed file"), b"pack");

    // Same size, other bytes: nothing is hashed at a start.
    fs::write(&pack, b"PACK").expect("change the bytes");
    fs::write(installed.root.join("bin/run.exe"), b"RUN").expect("change a program's bytes");
    Files::for_start_chosen(&updates, None, &settings, &data).expect("same size, other bytes");
    let same = builds::installed(&data, &build).expect("Fast is still installed");
    assert!(!same.damaged);

    // A person edits a shipped settings or text file: another size starts as before.
    fs::write(installed.root.join("settings.ini"), b"volume=100").expect("edit a setting");
    fs::write(installed.root.join("readme.txt"), b"").expect("cut a text file");
    fs::write(&pack, b"packed").expect("write another size into data");
    Files::for_start_chosen(&updates, None, &settings, &data).expect("edited files start");
    let edited = builds::installed(&data, &build).expect("Fast is still installed");
    assert!(!edited.damaged);
    assert!(
        builds::installed_state(&data, &build)
            .ok()
            .flatten()
            .is_some_and(|found| !found.damaged)
    );

    // A program file of another size, whatever the case of its ending, refuses the start by name
    // and keeps the build installed for Storage and the Builds page.
    for name in [
        "bin/run.exe",
        "lib/core.dll",
        "lib/libx.so",
        "lib/mod.asi",
        "lib/UPPER.DLL",
    ] {
        install().expect("install Fast again");
        let installed = builds::installed(&data, &build).expect("Fast is installed again");
        let path = installed.root.join(name);
        let mut bytes = fs::read(&path).expect("the program file");
        bytes.push(b'x');
        fs::write(&path, bytes).expect("write another size");
        refused_and_repaired(&format!("{name} of another size"));
    }

    // A file or folder that is missing counts for every kind.
    for (name, folder) in [
        ("settings.ini", false),
        ("bin/run.exe", false),
        ("data", true),
    ] {
        install().expect("install Fast again");
        let installed = builds::installed(&data, &build).expect("Fast is installed again");
        let path = installed.root.join(name);
        if folder {
            fs::remove_dir_all(&path).expect("remove the folder");
        } else {
            fs::remove_file(&path).expect("remove the file");
        }
        refused_and_repaired(&format!("{name} missing"));
    }
}

/// The one selection seam the window and the command line share takes the saved build's
/// installed files in larp's place with no card, and refuses what it cannot start by name.
#[test]
fn the_shared_start_seam_chooses_the_saved_build_without_a_card() {
    use crate::engine::builds::{self, Release};
    use crate::engine::fetch::{Archive, Conduct};
    use crate::engine::test_server::Server;

    let folder = Scratch::new("files-start-chosen");
    let data = folder.0.join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["builds"] = json!([{
        "id": "fast",
        "name": "Fast",
        "line": "A build of the test's own.",
        "repository": "https://forge.example/maker/fast",
        "executable": "bin/run.exe",
        "systems": ["linux"],
    }]);
    let updates = updates(&folder.0, &list.to_string(), None);
    let mut settings = state::Settings::default();
    let official = Files::for_start_chosen(&updates, None, &settings, &data)
        .expect("larp's files without a card");
    assert_eq!(official.build, None);
    settings.build = Some("fast".to_owned());
    assert_eq!(
        Files::for_start_chosen(&updates, None, &settings, &data),
        Err(FilesError::BuildNotInstalled {
            id: "fast".to_owned(),
            name: Some("Fast".to_owned()),
        })
    );
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    archive
        .start_file("bin/run.exe", zip::write::SimpleFileOptions::default())
        .expect("pack the executable");
    archive.write_all(b"run").expect("write the executable");
    let archive = archive.finish().expect("end the archive").into_inner();
    let server = Server::of(&archive);
    let build = updates.with_lists(|lists| lists.current().builds[0].clone());
    let release = Release {
        version: "v1".to_owned(),
        published: 100,
        fraction: String::new(),
        asset: "fast.zip".to_owned(),
        size: archive.len() as u64,
        source: builds::Source::of(&build).key(),
        download: crate::engine::fetch::Download::Single(server.address("fast.zip")),
        sums: None,
        archive: Archive::Zip,
    };
    builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &release,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install Fast");
    settings.warned_builds.insert("fast".into());
    assert_eq!(
        Files::for_start_chosen(&updates, None, &settings, &data),
        Err(FilesError::BuildNotInstalled {
            id: "fast".to_owned(),
            name: Some("Fast".to_owned()),
        })
    );
    settings
        .warned_sources
        .insert("fast".into(), builds::Source::of(&build));
    let chosen = Files::for_start_chosen(&updates, None, &settings, &data)
        .expect("Fast in larp's place without a card");
    assert_eq!(
        chosen.build,
        Some(builds::Installed {
            source: release.source,
            sha256: sha256(&archive),
            fraction: String::new(),
            id: "fast".to_owned(),
            version: "v1".to_owned(),
            published: 100,
            root: data.join(FAST_FILES),
            executable: PathBuf::from("bin/run.exe"),
            damaged: false,
            rules: crate::engine::list::Rules::default(),
            direct3d: None,
            engine: crate::engine::list::Engine::Larp,
        })
    );

    // Confirmed and installed, it still starts only on a card its entry in use is for, and the
    // refusal carries the cards of the entry.
    let refused = |cards| {
        Err(FilesError::BuildNotForCard {
            name: "Fast".to_owned(),
            cards,
        })
    };
    let two = || OtherCards::Of(vec![CardMaker::Amd, CardMaker::Intel]);
    let elsewhere = || {
        Err(FilesError::BuildNotForSystem {
            name: "Fast".to_owned(),
            systems: vec![System::Windows],
        })
    };
    for (case, systems, makers, not_makers, outcomes) in [
        (
            "only",
            "linux",
            json!(["amd", "intel"]),
            json!([]),
            [
                Ok(chosen.build.clone()),
                refused(two()),
                refused(two()),
                refused(two()),
            ],
        ),
        (
            "every-other",
            "linux",
            json!([]),
            json!(["nvidia"]),
            [
                Ok(chosen.build.clone()),
                refused(OtherCards::NotOf(CardMaker::Nvidia)),
                Ok(chosen.build.clone()),
                Ok(chosen.build.clone()),
            ],
        ),
        (
            "elsewhere",
            "windows",
            json!(["amd"]),
            json!([]),
            [elsewhere(), elsewhere(), elsewhere(), elsewhere()],
        ),
    ] {
        list["builds"][0]["systems"] = json!([systems]);
        list["builds"][0]["makers"] = makers;
        list["builds"][0]["not_makers"] = not_makers;
        let config = folder.0.join(case);
        let lists = Lists::open_from(&config, KEY, &list.to_string()).expect("the restricted list");
        let restricted =
            Updates::start(lists, &config, None, false, |_| {}).expect("the update thread");
        let cards = [
            Some(Maker::Amd),
            Some(Maker::Nvidia),
            Some(Maker::Other),
            None,
        ];
        for (maker, outcome) in cards.into_iter().zip(outcomes) {
            let card = maker.map(card);
            let files = Files::for_start_chosen(&restricted, card.as_ref(), &settings, &data);
            assert_eq!(files.map(|files| files.build), outcome, "{case}: {maker:?}");
        }
    }
    // The try yes makes a build the list keeps for another system or card start, for exactly
    // this source.
    settings
        .tried_sources
        .insert("fast".into(), builds::Source::of(&build));
    for (case, systems, makers) in [
        ("elsewhere-tried", "windows", json!(["amd"])),
        ("only-tried", "linux", json!(["amd", "intel"])),
    ] {
        list["builds"][0]["systems"] = json!([systems]);
        list["builds"][0]["makers"] = makers;
        list["builds"][0]["not_makers"] = json!([]);
        let config = folder.0.join(case);
        let lists = Lists::open_from(&config, KEY, &list.to_string()).expect("the restricted list");
        let restricted =
            Updates::start(lists, &config, None, false, |_| {}).expect("the update thread");
        let nvidia = card(Maker::Nvidia);
        assert_eq!(
            Files::for_start_chosen(&restricted, Some(&nvidia), &settings, &data)
                .map(|files| files.build),
            Ok(chosen.build.clone()),
            "{case}"
        );
    }
    let mut moved = list["builds"][0].clone();
    moved["repository"] = json!("https://forge.example/maker/fast-moved");
    moved["systems"] = json!(["linux"]);
    list["builds"][0] = moved;
    let config = folder.0.join("moved");
    let lists = Lists::open_from(&config, KEY, &list.to_string()).expect("the moved list");
    let restricted =
        Updates::start(lists, &config, None, false, |_| {}).expect("the update thread");
    assert_eq!(
        Files::for_start_chosen(&restricted, Some(&card(Maker::Nvidia)), &settings, &data)
            .map(|files| files.build),
        Err(FilesError::BuildNotForCard {
            name: "Fast".to_owned(),
            cards: OtherCards::Of(vec![CardMaker::Amd, CardMaker::Intel]),
        })
    );
    settings.build = Some("gone".into());
    assert_eq!(
        Files::for_start_chosen(&updates, None, &settings, &data),
        Err(FilesError::BuildNotInstalled {
            id: "gone".to_owned(),
            name: None,
        })
    );
}

#[test]
fn a_started_proton_the_list_refuses_with_the_lists_off_is_left_out_for_the_tested_one() {
    let folder = Scratch::new("files-start-proton");
    let data = folder.0.join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let updates = updates(&folder.0, BUILT_IN, None);
    let proton = folder.0.join("GE-Proton9-1");
    fs::create_dir_all(&proton).expect("make the older Proton");
    fs::write(proton.join("proton"), "#!/bin/sh\n").expect("write the script");
    fs::write(
        proton.join("toolmanifest.vdf"),
        "\"manifest\"\n{\n  \"require_tool_appid\" \"1628350\"\n}\n",
    )
    .expect("write the older manifest");
    let path = fs::canonicalize(&proton).expect("the Proton's folder");
    let mut settings = state::Settings::default();
    settings.proton = state::Proton::installed(path.clone());
    let files = Files::for_start_chosen(&updates, None, &settings, &data).expect("the files");
    assert_eq!(files.overrides, list::Overrides::strict());
    assert!(
        matches!(files.proton, Proton::Download(_)),
        "the refused older Proton was not left out: {:?}",
        files.proton
    );
    settings.lists_off = true;
    let files = Files::for_start_chosen(&updates, None, &settings, &data).expect("the files");
    assert_eq!(files.proton, Proton::Installed(path));
}

/// K-3: on Linux a build whose entry names `direct3d` is offered with and without the list's
/// component, and its files and downloads are what they were before.
#[test]
fn a_build_that_names_direct3d_is_offered_on_linux_with_or_without_the_component() {
    use crate::engine::builds::{self, Release};
    use crate::engine::fetch::{Archive, Conduct};
    use crate::engine::test_server::Server;

    let folder = Scratch::new("files-direct3d-linux");
    let data = folder.0.join("data");
    fs::create_dir_all(&data).expect("make the data folder");
    let entry_of = |direct3d: Option<&str>| {
        let mut entry = json!({
            "id": "fast",
            "name": "Fast",
            "line": "A build of the test's own.",
            "repository": "https://forge.example/maker/fast",
            "executable": "bin/run.exe",
            "systems": ["linux"],
        });
        if let Some(direct3d) = direct3d {
            entry["direct3d"] = json!(direct3d);
        }
        entry
    };
    let list_text = |direct3d: Option<&str>, component: bool| {
        let mut value: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
        value["builds"] = json!([entry_of(direct3d)]);
        if component {
            value["direct3d"] = json!({
                "version": "620",
                "files": [{
                    "addresses": ["https://files.example/direct3d.zip"],
                    "size": 35_006_223_u64,
                    "sha256": "70".repeat(32),
                    "kind": "zip",
                }],
            });
        }
        value.to_string()
    };
    let updates_before = updates(
        &folder.0.join("updates-install"),
        &list_text(None, false),
        Some(CardMaker::Nvidia),
    );
    let build = updates_before.with_lists(|lists| lists.current().builds[0].clone());
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    archive
        .start_file("bin/run.exe", zip::write::SimpleFileOptions::default())
        .expect("pack the executable");
    archive.write_all(b"run").expect("write the executable");
    let archive = archive.finish().expect("end the archive").into_inner();
    let server = Server::of(&archive);
    let release = Release {
        version: "v1".to_owned(),
        published: 100,
        fraction: String::new(),
        asset: "fast.zip".to_owned(),
        size: archive.len() as u64,
        source: builds::Source::of(&build).key(),
        download: crate::engine::fetch::Download::Single(server.address("fast.zip")),
        sums: None,
        archive: Archive::Zip,
    };
    builds::install_with(
        &Conduct::through(server.door),
        &data,
        &build,
        &release,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install Fast");
    let mut expected: Option<Files> = None;
    for (label, direct3d, component) in [
        ("neither", None, false),
        ("entry only", Some("620"), false),
        ("entry and component", Some("620"), true),
        ("component only", None, true),
    ] {
        let updates = updates(
            &folder
                .0
                .join(format!("updates-{}", label.replace(' ', "-"))),
            &list_text(direct3d, component),
            Some(CardMaker::Nvidia),
        );
        let entry = updates.with_lists(|lists| lists.current().builds[0].clone());
        assert_eq!(entry.direct3d.as_deref(), direct3d, "{label}");
        let mut settings = state::Settings::default();
        settings.build = Some("fast".to_owned());
        settings
            .warned_sources
            .insert("fast".to_owned(), builds::Source::of(&entry));
        let files = Files::for_start_chosen(&updates, Some(&card(Maker::Nvidia)), &settings, &data)
            .unwrap_or_else(|error| panic!("{label}: the build is offered: {error:?}"));
        assert_eq!(
            files.build.as_ref().map(|build| build.id.as_str()),
            Some("fast"),
            "{label}"
        );
        let Proton::Download(proton) = &files.proton else {
            unreachable!("the list's Proton is downloaded")
        };
        assert_eq!(
            still_to_download(&data, &files),
            proton.size
                + files.umu.size
                + files.sdl3.size
                + files.shader_compiler.size
                + files.runtime.size,
            "{label}: the downloads are what they were"
        );
        match &expected {
            None => expected = Some(files),
            Some(first) => assert_eq!(&files, first, "{label}"),
        }
    }
}
