//! VIctory from the signed list to its first program: two editions in one repository, their
//! archives in parts, and the release's own word on its program.

use serde_json::{Value, json};

use super::files::{card, updates};
use super::*;
use crate::engine::builds::tests::{Answer, Forge, release};
use crate::engine::builds::{self, InstallError, Newest, Source};
use crate::engine::find::join::Joined;
use crate::engine::hardware::Maker;
use crate::engine::launch::{self, Desktop, Inputs};
use crate::engine::list::{Build, Engine};
use crate::engine::state::Settings;
use crate::engine::victory;

const RELEASES: &str = "/forge.example/api/v1/repos/maker/engines/releases";
const BUILT_IN: &str = include_str!("../../../src/engine/list/built-in.json");

/// The built-in list with both editions of one repository.
fn list_text() -> String {
    let mut list: Value = serde_json::from_str(BUILT_IN).expect("the built-in list");
    list["builds"] = json!([
        {
            "id": "radeon",
            "name": "Engine",
            "line": "Its own engine.",
            "engine": "victory",
            "repository": "https://forge.example/maker/engines",
            "executable": "engine-amd.exe",
            "tag_prefix": "v",
            "archive_name": "engine-v{version}-x64.zip",
            "systems": ["linux", "windows"],
            "makers": ["amd"],
        },
        {
            "id": "geforce",
            "name": "Engine NVIDIA",
            "line": "Its own engine.",
            "engine": "victory",
            "repository": "https://forge.example/maker/engines",
            "executable": "engine-nvidia.exe",
            "tag_prefix": "v",
            "tag_suffix": "-nvidia",
            "archive_name": "engine-nvidia-{version}-x64.zip",
            "systems": ["linux", "windows"],
            "makers": ["nvidia"],
        },
    ]);
    list.to_string()
}

/// A release's archive whose program is `program`, with this `build-info.json` where it has one.
fn archive(name: &str, program: &[u8], info: Option<&str>) -> Vec<u8> {
    let mut entries = vec![
        file(name, program, 0o644),
        file("fsr/loader.dll", b"fsr", 0o644),
        file("mods/menu.asi", b"the maker's menu", 0o644),
    ];
    if let Some(info) = info {
        entries.push(file("build-info.json", info.as_bytes(), 0o644));
    }
    zip(&entries)
}

fn info_of(program: &[u8]) -> String {
    json!({ "commit": "830fb691", "dirty": false, "sha256": sha256(program).to_string() })
        .to_string()
}

/// A release of `tag` that holds `whole` in `count` parts, with the maker's list of sums.
fn in_parts(
    forge: &Forge,
    tag: &str,
    published: &str,
    name: &str,
    whole: &[u8],
    count: usize,
) -> Value {
    let sums = format!("{}  {name}\n", sha256(whole));
    let path = format!("/{tag}/sums");
    let mut assets = vec![(
        "SHA256SUMS.txt".to_owned(),
        sums.len() as u64,
        forge.address(&path),
    )];
    forge.put(&path, Answer::Body(sums));
    let size = whole.len().div_ceil(count);
    for (index, part) in whole.chunks(size).enumerate() {
        let part_name = format!("{name}.{:03}", index + 1);
        let path = format!("/{tag}/{part_name}");
        forge.put(&path, Answer::File(part.to_vec()));
        assets.push((part_name, part.len() as u64, forge.address(&path)));
    }
    assert_eq!(assets.len(), count + 1, "the parts");
    let assets: Vec<(&str, u64, String)> = assets
        .iter()
        .map(|(name, size, address)| (name.as_str(), *size, address.clone()))
        .collect();
    release(tag, false, published, &assets)
}

fn install(
    fixture: &Fixture,
    forge: &Forge,
    build: &Build,
) -> Result<builds::Installed, InstallError> {
    let mut newest = Newest::default();
    let release = newest
        .look_up_with(&forge.pace(), build, &Cancel::default())
        .expect("find the release");
    builds::install_with(
        &forge.conduct(),
        &fixture.data,
        build,
        release,
        &Cancel::default(),
        &mut |_| {},
    )
}

/// A person with an empty data folder installs either edition and starts it: each finds its own
/// newest release beside the other's, a launcher's and a catalog's, and a yes to another engine
/// of the same entry starts nothing.
#[test]
fn each_edition_goes_from_the_list_and_its_parts_to_its_first_program() {
    let fixture = Fixture::new("victory");
    let forge = Forge::start();
    let program = b"echo \"engine $*\"; ls \"$(dirname \"$0\")\"\n";
    let whole = |name: &str| archive(name, program, Some(&info_of(program)));
    let later = |tag: &str| release(tag, false, "2026-12-30T10:00:00Z", &[]);
    let releases = json!([
        later("launcher-v2.11.0"),
        later("engine-catalog"),
        in_parts(
            &forge,
            "v1.1.0-nvidia",
            "2026-12-29T10:00:00Z",
            "engine-nvidia-1.1.0-x64.zip",
            &whole("engine-nvidia.exe"),
            9,
        ),
        in_parts(
            &forge,
            "v3.4.1",
            "2026-12-28T10:00:00Z",
            "engine-v3.4.1-x64.zip",
            &whole("engine-amd.exe"),
            4,
        ),
    ]);
    forge.put(RELEASES, Answer::Body(releases.to_string()));
    let updates = updates(&fixture.scratch.0, &list_text(), None);
    let game = Joined {
        folder: fixture.home.join("original"),
        exe: fixture.home.join("original/start.exe"),
        read_only: vec![fixture.home.join("original")],
        kept: Vec::new(),
    };
    for (index, version, maker) in [
        (0, "v3.4.1", Maker::Amd),
        (1, "v1.1.0-nvidia", Maker::Nvidia),
    ] {
        let build = updates.with_lists(|lists| lists.current().builds[index].clone());
        let installed = install(&fixture, &forge, &build).expect("install the edition");
        assert_eq!(installed.version, version);
        assert_eq!(installed.engine, Engine::Victory);

        let card = card(maker);
        let mut settings = Settings::default();
        settings.sandbox_off = true;
        settings.build = Some(build.id.clone());
        let as_larp = Build {
            engine: Engine::Larp,
            ..build.clone()
        };
        let mut chosen = |said_yes_to: &Build| {
            settings
                .warned_sources
                .insert(build.id.clone(), Source::of(said_yes_to));
            Files::for_start_chosen(&updates, Some(&card), &settings, &fixture.data)
        };
        assert!(matches!(
            chosen(&as_larp),
            Err(FilesError::BuildNotInstalled { .. })
        ));
        let chosen = chosen(&build).expect("the edition in larp's place").build;
        let files = Files {
            build: chosen,
            ..fixture.files()
        };
        assert!(victory::playable(&files).is_err());
        let mut ready = fixture.prepare(&files, &mut Vec::new()).expect("the setup");
        // Runs the program the batch file names, as umu and `cmd` do.
        ready.umu_run = fixture.scratch.0.join("umu");
        fs::write(
            &ready.umu_run,
            "#!/bin/sh\nexec sh \"$(printf '%s' \"$SIXSTAR_LARP\" | sed 's/^Z://; s/\\\\/\\//g')\" \
             run game\n",
        )
        .expect("write umu");
        fs::set_permissions(&ready.umu_run, fs::Permissions::from_mode(0o755)).expect("its mode");
        let log = fixture.data.join(format!("logs/{}.log", build.id));
        let start = launch::plan(&Inputs {
            settings: &settings,
            card: Some(&card),
            preset: &[],
            ready: &ready,
            game: &game,
            data_folder: &fixture.data,
            log: &log,
            wayland: None,
            processors: 4,
            build: files.build.as_ref(),
        })
        .expect("the start");
        let desktop = Desktop {
            host: fixture.host(),
            environment: BTreeMap::from([("PATH".into(), "/usr/bin:/bin".into())]),
            session_bus: None,
        };
        let outcome = launch::start(&start, &desktop, |_| {})
            .expect("the engine starts")
            .wait();
        assert_eq!(
            fs::read_to_string(outcome.log).expect("the run log"),
            format!(
                "engine run game\nbuild-info.json\n{}\nfsr\n",
                build.executable
            )
        );
    }
}

/// A download whose program is not the one its own release names never gets installed, and the
/// version before it stays.
#[test]
fn a_release_that_does_not_name_its_program_is_not_installed() {
    let fixture = Fixture::new("victory-info");
    let forge = Forge::start();
    let updates = updates(&fixture.scratch.0, &list_text(), None);
    let build = updates.with_lists(|lists| lists.current().builds[0].clone());
    let serve = |tag: &str, program: &[u8], info: Option<&str>| {
        let whole = archive("engine-amd.exe", program, info);
        let name = format!("engine-{tag}-x64.zip");
        let releases = json!([in_parts(
            &forge,
            tag,
            "2026-12-28T10:00:00Z",
            &name,
            &whole,
            2
        )]);
        forge.put(RELEASES, Answer::Body(releases.to_string()));
    };
    serve("v1", b"first", Some(&info_of(b"first")));
    let first = install(&fixture, &forge, &build).expect("install the first version");
    let other = info_of(b"another program");
    for (tag, info) in [
        ("v2", Some(other.as_str())),
        ("v3", None),
        ("v4", Some("{\"commit\": \"830fb691\"}")),
    ] {
        serve(tag, b"second", info);
        let refused = install(&fixture, &forge, &build);
        assert!(
            matches!(refused, Err(InstallError::Fetch { .. })),
            "{tag}: {refused:?}"
        );
        let maker = first.root.ancestors().nth(2).expect("the maker's folder");
        assert!(!maker.join(tag).exists(), "{tag} is left");
        assert_eq!(
            builds::installed(&fixture.data, &build).as_ref(),
            Some(&first),
            "{tag}"
        );
    }
}
