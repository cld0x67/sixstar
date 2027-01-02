//! Installing, updating and removing builds: the download without a SHA-256 of the list's, the
//! executable the list names, and what stays untouched.

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::sync::mpsc;

use aws_lc_rs::digest;

use super::*;
use crate::engine::builds;
use crate::engine::fetch::{Existing, Kind, Package, Step, fetch_with};
use crate::engine::test_server::send_whole;

const REPOSITORY: &str = "https://example.org/maker/fast";
const EXECUTABLE: &str = "bin/run.exe";
/// `2026-12-13T03:38:44Z` as Python's `datetime.fromisoformat(..).timestamp()` counts it.
const V1_4_0: u64 = 1_797_133_124;
const DATA: &str = "SIXSTAR_TEST_DATA";
const DOOR: &str = "SIXSTAR_TEST_DOOR";
const EVENT: &str = "SIXSTAR_TEST_EVENT";
#[cfg(unix)]
const SIGABRT: i32 = 6;

/// A release packed as some makers pack theirs: one folder around everything, `\` between the
/// parts of each name, and a `D3D12` folder beside the executable.
fn wrapped(version: &str) -> Vec<u8> {
    let names = [
        format!("Fast {version}\\"),
        format!("Fast {version}\\bin\\"),
        format!("Fast {version}\\bin\\run.exe"),
        format!("Fast {version}\\bin\\D3D12\\core.dll"),
        format!("Fast {version}\\notes.txt"),
    ];
    let run = format!("run {version}");
    zip_of(&[
        (&names[0], b"", false),
        (&names[1], b"", false),
        (&names[2], run.as_bytes(), true),
        (&names[3], b"core", false),
        (&names[4], b"notes", false),
    ])
}

#[cfg(target_os = "linux")]
const OPTIONS_EXAMPLE: &[u8] = b"[larp]\ncard_budget = 4096\n";

/// `wrapped` with larp's `options.example.ini` at the top of the release, from which larp copies
/// its `options.ini` into the prepared folder.
#[cfg(target_os = "linux")]
fn wrapped_with_options(version: &str) -> Vec<u8> {
    let names = [
        format!("Fast {version}\\"),
        format!("Fast {version}\\bin\\"),
        format!("Fast {version}\\bin\\run.exe"),
        format!("Fast {version}\\options.example.ini"),
    ];
    let run = format!("run {version}");
    zip_of(&[
        (&names[0], b"", false),
        (&names[1], b"", false),
        (&names[2], run.as_bytes(), true),
        (&names[3], OPTIONS_EXAMPLE, false),
    ])
}

/// What a lookup would find for an archive at `address`.
fn release_at(address: String, version: &str, published: u64, archive: &[u8]) -> Release {
    Release {
        version: version.to_owned(),
        published,
        fraction: String::new(),
        asset: "fast-win64.zip".to_owned(),
        size: archive.len() as u64,
        source: key("fast").parse().unwrap(),
        download: Download::Single(address),
        sums: None,
        archive: Archive::Zip,
    }
}

fn fast() -> Build {
    build("fast", REPOSITORY, EXECUTABLE)
}

fn fast_folder(data: &Path) -> PathBuf {
    data.join("tools").join(maker_folder(key("fast")))
}

fn install_quick(
    data: &Path,
    door: &Server,
    build: &Build,
    release: &Release,
) -> Result<Installed, InstallError> {
    install_with(
        &Conduct::through(door.door),
        data,
        build,
        release,
        &Cancel::default(),
        &mut |_| {},
    )
}

/// Installs `version` of `build` from a server of its own.
fn install_version(data: &Path, build: &Build, version: &str, published: u64) -> Installed {
    let archive = wrapped(version);
    let server = Server::of(&archive);
    let mut release = release_at(server.address("fast.zip"), version, published, &archive);
    release.source = Source::of(build).key();
    install_quick(data, &server, build, &release).expect("install a version")
}

/// The installed version that `install_version` leaves for `version`.
fn installed_as(data: &Path, id: &str, version: &str, published: u64) -> Installed {
    Installed {
        source: key(id).parse().unwrap(),
        sha256: sha256_of(&wrapped(version)).into(),
        id: id.to_owned(),
        version: version.to_owned(),
        published,
        fraction: String::new(),
        root: data
            .join("tools")
            .join(maker_folder(key(id)))
            .join(version)
            .join("files")
            .join(format!("Fast {version}")),
        executable: PathBuf::from(EXECUTABLE),
        damaged: false,
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: Engine::Larp,
    }
}

/// Everything below the data folder but the build `id`'s own folders.
fn all_but(data: &Path, id: &str) -> BTreeMap<String, String> {
    let own = [
        format!("tools/{}", maker_folder(key(id))),
        format!(
            "tools/.setup/makers/{}",
            &key(id)[..if cfg!(windows) { 16 } else { 64 }]
        ),
    ];
    tree(data)
        .into_iter()
        .filter(|(name, _)| {
            !own.iter()
                .any(|folder| name == folder || name.starts_with(&format!("{folder}/")))
        })
        .collect()
}

/// What lies in a data folder before a build comes: larp, the game's saves and a mod.
fn lived_in(data: &Path) {
    for (path, content) in [
        ("tools/larp/v1.3.1/files/Larp/bin/larp.exe", "larp"),
        ("tools/.setup/larp/v1.3.1+3.4.22/bin/SDL3.dll", "sdl3"),
        ("game/data/00000000/saves/slot1", "save"),
        ("game/data/00000000/settings.ini", "[game]"),
        ("game/mods/trainer.asi", "mod"),
    ] {
        let path = data.join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("make the folder");
        fs::write(path, content).expect("write the file");
    }
}

#[test]
fn a_build_installs_without_a_listed_sha256_and_leaves_larp_other_builds_and_saves_alone() {
    let data = Scratch::new("install");
    lived_in(&data);
    let forge = Forge::start();
    let other_repository = "https://example.org/someone/other";
    let other = build("other", other_repository, EXECUTABLE);
    let other_release = serve(&forge, &other, "v9", "2026-12-11T19:04:15Z", &wrapped("v9"));
    install_with(
        &forge.conduct(),
        &data,
        &other,
        &other_release,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install the other build");
    let before = all_but(&data, "fast");

    let release = serve(
        &forge,
        &fast(),
        "v1.4.0",
        "2026-12-13T03:38:44Z",
        &wrapped("v1.4.0"),
    );
    let mut seen = Vec::new();
    let installed = install_with(
        &forge.conduct(),
        &data,
        &fast(),
        &release,
        &Cancel::default(),
        &mut |progress| seen.push(progress.step),
    )
    .expect("install the build");

    let expected_installed = installed_as(&data, "fast", "v1.4.0", V1_4_0);
    assert_eq!(installed, expected_installed);
    assert_eq!(
        tree(&fast_folder(&data).join("v1.4.0/files")),
        expected(&[
            ("Fast v1.4.0", "folder"),
            ("Fast v1.4.0/bin", "folder"),
            ("Fast v1.4.0/bin/D3D12", "folder"),
            ("Fast v1.4.0/bin/D3D12/core.dll", "core"),
            ("Fast v1.4.0/bin/run.exe", "run v1.4.0"),
            ("Fast v1.4.0/notes.txt", "notes"),
        ])
    );
    assert!(
        seen.contains(&Step::Downloading) && seen.contains(&Step::Unpacking),
        "{seen:?}"
    );
    assert_eq!(all_but(&data, "fast"), before);
    // Found again from the disk alone, as a later start finds it.
    assert_eq!(builds::installed(&data, &fast()), Some(expected_installed));
    assert_eq!(
        builds::installed(&data, &other),
        Some(installed_as(&data, "other", "v9", 1_797_015_855))
    );
}

fn sha256_of(bytes: &[u8]) -> Sha256Bytes {
    let mut sum = [0; 32];
    sum.copy_from_slice(digest::digest(&digest::SHA256, bytes).as_ref());
    sum
}

type Sha256Bytes = [u8; 32];

#[test]
fn a_pinned_package_that_differs_from_the_archive_is_still_refused_where_the_build_is_taken() {
    let data = Scratch::new("pinned");
    let archive = wrapped("v1");
    let server = Server::of(&archive);
    let size = archive.len() as u64;
    let pinned = |size: u64, sha256: Sha256Bytes| Package {
        name: "larp".to_owned(),
        version: "v1".to_owned(),
        addresses: vec![server.address("fast.zip")],
        size,
        sha256: sha256.into(),
        kind: Kind::Zip,
        unpacked_size: 1 << 20,
    };
    let fetch = |package: &Package| {
        fetch_with(
            &Conduct::through(server.door),
            &data,
            package,
            Existing::Trust,
            &Cancel::default(),
            &mut |_| {},
        )
    };
    let right = sha256_of(&archive);
    let wrong = [0x5a; 32];
    let refused = fetch(&pinned(size, wrong));
    assert!(
        matches!(
            &refused,
            Err(FetchError::WrongSha256 { expected, found, .. })
                if *expected == wrong.into() && *found == right.into()
        ),
        "{refused:?}"
    );
    let refused = fetch(&pinned(size + 1, right));
    assert!(
        matches!(
            &refused,
            Err(FetchError::WrongSize { expected, found: Some(found), .. })
                if *expected == size + 1 && *found == size
        ),
        "{refused:?}"
    );
    assert!(!data.join("tools/larp/v1").exists());

    let release = release_at(server.address("fast.zip"), "v1", V1_4_0, &archive);
    let installed = install_quick(&data, &server, &fast(), &release).expect("take the build");
    assert_eq!(installed, installed_as(&data, "fast", "v1", V1_4_0));
    // The control: the pinned package with the archive's own size and SHA-256 is taken too.
    fetch(&pinned(size, right)).expect("the pinned package that matches");
}

#[test]
fn a_cut_download_resumes_only_where_the_server_promises_the_same_file() {
    let archive = wrapped("v1");
    let half = archive.len() / 2;

    // No entity tag and no date: what came after the cut cannot be joined to what came before.
    let data = Scratch::new("cut-unproven");
    let served = archive.clone();
    let server = Server::start(
        move |number, request, stream| match (number, request.from) {
            (0, _) => {
                head(
                    stream,
                    "200 OK",
                    &format!("Content-Length: {}\r\n", served.len()),
                )?;
                stream.write_all(&served[..half])
            }
            (_, Some(from)) => {
                let other = vec![b'x'; served.len() - from];
                let (last, size) = (served.len() - 1, served.len());
                head(
                    stream,
                    "206 Partial Content",
                    &format!(
                        "Content-Length: {}\r\nContent-Range: bytes {from}-{last}/{size}\r\n",
                        other.len()
                    ),
                )?;
                stream.write_all(&other)
            }
            (_, None) => send_whole(stream, &served),
        },
    );
    let release = release_at(server.address("fast.zip"), "v1", V1_4_0, &archive);
    let installed =
        install_quick(&data, &server, &fast(), &release).expect("install after the cut");
    assert_eq!(server.starts(), [0, half, 0]);
    assert_eq!(
        fs::read(installed.root.join(EXECUTABLE)).expect("the executable"),
        b"run v1"
    );

    // An entity tag the server keeps: the rest is asked for and joined.
    let data = Scratch::new("cut-resumed");
    let served = archive.clone();
    let server = Server::start(move |number, request, stream| {
        send_file(
            stream,
            request,
            &served,
            "\"v1\"",
            (number == 0).then_some(half),
        )
    });
    let release = release_at(server.address("fast.zip"), "v1", V1_4_0, &archive);
    let installed =
        install_quick(&data, &server, &fast(), &release).expect("install after the cut");
    assert_eq!(server.starts(), [0, half]);
    assert_eq!(
        fs::read(installed.root.join(EXECUTABLE)).expect("the executable"),
        b"run v1"
    );
}

/// A server that sends half the archive and then nothing for a minute.
fn stalling(archive: &[u8]) -> Server {
    let served = archive.to_vec();
    Server::start(move |_, _, stream| {
        head(
            stream,
            "200 OK",
            &format!("Content-Length: {}\r\n", served.len()),
        )?;
        stream.write_all(&served[..served.len() / 2])?;
        stream.flush()?;
        thread::sleep(Duration::from_secs(60));
        Ok(())
    })
}

#[test]
fn a_cancel_ends_an_update_within_a_second_and_the_version_before_stays() {
    let data = Scratch::new("cancel");
    let before = install_version(&data, &fast(), "v1", V1_4_0);
    let archive = wrapped("v2");
    let server = stalling(&archive);
    let release = release_at(server.address("fast.zip"), "v2", V1_4_0 + 1, &archive);
    let cancel = Cancel::default();
    let canceller = cancel.clone();
    let (loading, loaded) = mpsc::channel();
    let cancelling = thread::spawn(move || {
        loaded.recv().expect("the first bytes came");
        let at = Instant::now();
        canceller.cancel();
        at
    });
    let result = install_with(
        &Conduct::through(server.door),
        &data,
        &fast(),
        &release,
        &cancel,
        &mut |progress| {
            if progress.step == Step::Downloading
                && progress.done > 0
                && let Err(_told_already) = loading.send(())
            {}
        },
    );
    let ended = Instant::now();
    let cancelled_at = cancelling.join().expect("the cancelling thread");
    assert!(matches!(result, Err(InstallError::Cancelled)), "{result:?}");
    assert!(
        ended.duration_since(cancelled_at) < Duration::from_secs(1),
        "{:?}",
        ended.duration_since(cancelled_at)
    );
    assert_eq!(builds::installed(&data, &fast()), Some(before.clone()));
    assert_eq!(versions(&data, "fast"), ["v1"]);
    assert_eq!(
        fs::read(before.root.join(EXECUTABLE)).expect("the version before"),
        b"run v1"
    );
}

#[test]
fn a_failed_update_keeps_the_version_before_and_a_completed_one_replaces_it() {
    let data = Scratch::new("update");
    let first = install_version(&data, &fast(), "v1", V1_4_0);
    #[cfg(target_os = "linux")]
    let started = start_folder(&data, &first);

    let broken = b"not an archive at all".to_vec();
    let server = Server::of(&broken);
    let release = release_at(server.address("fast.zip"), "v2", V1_4_0 + 1, &broken);
    let result = install_quick(&data, &server, &fast(), &release);
    assert!(
        matches!(
            &result,
            Err(InstallError::Fetch { id, version, source })
                if id == "fast"
                    && version == "v2"
                    && matches!(**source, FetchError::Archive { .. })
        ),
        "{result:?}"
    );
    assert_eq!(builds::installed(&data, &fast()), Some(first.clone()));
    assert_eq!(versions(&data, "fast"), ["v1"]);

    let second = install_version(&data, &fast(), "v2", V1_4_0 + 1);
    assert_eq!(second, installed_as(&data, "fast", "v2", V1_4_0 + 1));
    assert_eq!(builds::installed(&data, &fast()), Some(second));
    assert_eq!(versions(&data, "fast"), ["v2"]);
    assert!(!first.root.exists());
    #[cfg(target_os = "linux")]
    assert!(!started.exists());
}

/// larp's `options.ini` in a build's prepared folder is larp's, not a person's: an update takes
/// the old version's folder and a removal the build's while the release still holds the example;
/// other bytes are a person's and keep all of it.
#[cfg(target_os = "linux")]
#[test]
fn larp_options_in_a_build_s_prepared_folder_go_with_it_while_other_bytes_stay() {
    for persons in [false, true] {
        let data = Scratch::new(if persons {
            "options-person"
        } else {
            "options-build"
        });
        let install = |data: &Path, version: &str, published: u64| {
            let archive = wrapped_with_options(version);
            let server = Server::of(&archive);
            let mut release = release_at(server.address("fast.zip"), version, published, &archive);
            release.source = Source::of(&fast()).key();
            install_quick(data, &server, &fast(), &release).expect("install the version")
        };
        let first = install(&data, "v1", V1_4_0);
        let old = start_folder(&data, &first);
        let options: &[u8] = if persons {
            b"[larp]\ncard_budget = 2048\n"
        } else {
            OPTIONS_EXAMPLE
        };
        fs::write(old.join("options.ini"), options).expect("larp writes options.ini");
        let second = install(&data, "v2", V1_4_0 + 1);
        assert_eq!(
            old.exists(),
            persons,
            "the old version's prepared folder stays, person's: {persons}"
        );
        assert_eq!(
            fs::read(old.join("options.ini")).ok().as_deref(),
            persons.then_some(options),
            "the old options.ini, person's: {persons}"
        );
        let current = start_folder(&data, &second);
        fs::write(current.join("options.ini"), OPTIONS_EXAMPLE).expect("larp writes options.ini");
        builds::remove_in(&data, &fast()).expect("remove the build");
        assert!(
            !current.exists(),
            "the build's prepared folder stays, person's: {persons}"
        );
        assert_eq!(
            fs::read(old.join("options.ini")).ok().as_deref(),
            persons.then_some(options),
            "the old options.ini after the removal, person's: {persons}"
        );
    }
}

/// The folder of links a start of the installed version makes, as the setup leaves it.
#[cfg(target_os = "linux")]
fn start_folder(data: &Path, installed: &Installed) -> PathBuf {
    let sdl3 = data.join("tools/sdl3");
    fs::create_dir_all(&sdl3).expect("make the folder");
    fs::write(sdl3.join("SDL3.dll"), "sdl3").expect("write SDL3.dll");
    let tools = Tools::find(data).expect("the tools folder");
    let exe = crate::engine::setup::prepare_build_in(&tools, installed, &sdl3)
        .expect("make the start folder");
    let folder = data
        .join("tools/.setup/makers")
        .join(installed.source.to_string())
        .join(&installed.version);
    assert_eq!(exe, folder.join(EXECUTABLE));
    folder
}

#[test]
fn the_executable_is_found_at_the_top_or_in_the_one_folder_and_nowhere_else() {
    let shapes: [(&str, Vec<Packed<'_>>, Result<&str, &str>); 6] = [
        (
            "at the top",
            vec![("bin/run.exe", b"run", true), ("data/a.bin", b"a", false)],
            Ok(""),
        ),
        (
            "in the one folder",
            vec![
                ("Fast/bin/run.exe", b"run", true),
                ("Fast/notes.txt", b"n", false),
            ],
            Ok("Fast"),
        ),
        (
            "missing",
            vec![("bin/other.exe", b"other", true)],
            Err("none"),
        ),
        (
            "in a folder beside a loose file",
            vec![
                ("Fast/bin/run.exe", b"run", true),
                ("README.txt", b"r", false),
            ],
            Err("none"),
        ),
        (
            "in two folders",
            vec![
                ("One/bin/run.exe", b"run", true),
                ("Two/bin/run.exe", b"run", true),
            ],
            Err("none"),
        ),
        (
            "at the top and in the one folder",
            vec![
                ("bin/run.exe", b"run", true),
                ("bin/bin/run.exe", b"run", true),
            ],
            Err("twice"),
        ),
    ];
    for (what, entries, outcome) in shapes {
        let data = Scratch::new("shapes");
        let archive = zip_of(&entries);
        let server = Server::of(&archive);
        let release = release_at(server.address("fast.zip"), "v1", V1_4_0, &archive);
        let result = install_quick(&data, &server, &fast(), &release);
        let files = fast_folder(&data).join("v1/files");
        match (outcome, result) {
            (Ok(folder), Ok(installed)) => {
                assert_eq!(installed.root, files.join(folder), "{what}");
                assert_eq!(builds::installed(&data, &fast()), Some(installed), "{what}");
            }
            (
                Err("none"),
                Err(InstallError::NoExecutable {
                    id,
                    version,
                    executable,
                }),
            )
            | (
                Err("twice"),
                Err(InstallError::TwoExecutables {
                    id,
                    version,
                    executable,
                }),
            ) => {
                assert_eq!(
                    (id.as_str(), version.as_str(), executable.as_str()),
                    ("fast", "v1", EXECUTABLE),
                    "{what}"
                );
            }
            (outcome, result) => panic!("{what}: expected {outcome:?}, got {result:?}"),
        }
        if outcome.is_err() {
            assert_eq!(versions(&data, "fast"), Vec::<String>::new(), "{what}");
            assert_eq!(builds::installed(&data, &fast()), None, "{what}");
        }
    }
}

#[test]
fn removing_a_build_removes_its_files_alone() {
    let data = Scratch::new("remove");
    lived_in(&data);
    let other = build("other", "https://example.org/someone/other", EXECUTABLE);
    install_version(&data, &other, "v9", 1);
    install_version(&data, &fast(), "v1", V1_4_0);
    #[cfg(target_os = "linux")]
    let [_, started] = [&other, &fast()].map(|build| {
        let installed = builds::installed(&data, build).expect("the installed build");
        start_folder(&data, &installed)
    });
    let before = all_but(&data, "fast");

    builds::remove_in(&data, &fast()).expect("remove the build");
    assert!(!fast_folder(&data).exists());
    #[cfg(target_os = "linux")]
    assert!(!started.parent().expect("the build's folder").exists());
    assert_eq!(all_but(&data, "fast"), before);
    assert_eq!(builds::installed(&data, &fast()), None);
    assert_eq!(
        builds::installed(&data, &other),
        Some(installed_as(&data, "other", "v9", 1))
    );
    // A build that is not there is removed already.
    builds::remove_in(&data, &fast()).expect("remove it again");
    assert_eq!(all_but(&data, "fast"), before);
    // An id that names no folder of one build's own removes nothing.
    for id in ["", ".", "..", "../other", "other/../..", ".hidden"] {
        let result = builds::remove_in(&data, &build(id, REPOSITORY, EXECUTABLE));
        assert!(
            matches!(&result, Err(InstallError::BadId { id: named }) if named == id),
            "{id:?}: {result:?}"
        );
        assert_eq!(all_but(&data, "fast"), before, "{id:?}");
    }
}

#[test]
fn one_install_at_a_time_and_a_leftover_blocks_no_later_one() {
    let data = Scratch::new("busy");
    let archive = wrapped("v1");
    let server = stalling(&archive);
    let release = release_at(server.address("fast.zip"), "v1", V1_4_0, &archive);
    let cancel = Cancel::default();
    let (loading, loaded) = mpsc::channel();
    let running = {
        let (data, release, cancel) = (data.to_path_buf(), release.clone(), cancel.clone());
        let door = server.door;
        thread::spawn(move || {
            install_with(
                &Conduct::through(door),
                &data,
                &fast(),
                &release,
                &cancel,
                &mut |progress| {
                    if progress.done > 0
                        && let Err(_told_already) = loading.send(())
                    {}
                },
            )
        })
    };
    loaded.recv().expect("the first install is under way");

    let slow = build("slow", "https://example.org/maker/slow", EXECUTABLE);
    for (what, result) in [
        (
            "the same build",
            install_quick(&data, &server, &fast(), &release).map(|_| ()),
        ),
        (
            "another build",
            install_quick(&data, &server, &slow, &release).map(|_| ()),
        ),
        ("a removal", builds::remove_in(&data, &fast())),
    ] {
        assert!(
            matches!(result, Err(InstallError::Busy)),
            "{what}: {result:?}"
        );
    }
    assert!(
        !data
            .join("tools")
            .join(maker_folder(&Source::of(&slow).key().to_string()))
            .exists()
    );

    cancel.cancel();
    let first = running.join().expect("the first install");
    assert!(matches!(first, Err(InstallError::Cancelled)), "{first:?}");
    assert!(
        fast_folder(&data).join(".v1.work").exists(),
        "the leftover of the cancelled install"
    );
    let whole = Server::of(&archive);
    let release = release_at(whole.address("fast.zip"), "v1", V1_4_0, &archive);
    let installed =
        install_quick(&data, &whole, &fast(), &release).expect("install after the leftover");
    assert_eq!(installed, installed_as(&data, "fast", "v1", V1_4_0));
    assert!(!fast_folder(&data).join(".v1.work").exists());
}

/// The steps an install takes after its download, each left half done as a kill leaves it: the
/// next install finishes it.
#[test]
fn an_install_killed_after_its_download_is_finished_by_the_next() {
    let data = Scratch::new("finish");
    let first = install_version(&data, &fast(), "v1", V1_4_0);
    let archive = wrapped("v2");
    let server = Server::of(&archive);
    let release = release_at(server.address("fast.zip"), "v2", V1_4_0 + 1, &archive);
    // Killed once the new version was complete, before the record named it.
    let unpinned = Unpinned {
        name: maker_folder(key("fast")),
        version: "v2".to_owned(),
        alternate: false,
        own_source: false,
        download: release.download.clone(),
        sums: None,
        size: release.size,
        archive: Archive::Zip,
    };
    fetch::fetch_unpinned(
        &Conduct::through(server.door),
        &data.join("tools"),
        &unpinned,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the new version");
    assert_eq!(builds::installed(&data, &fast()), Some(first.clone()));
    assert_eq!(versions(&data, "fast"), ["v1", "v2"]);
    let second = install_quick(&data, &server, &fast(), &release).expect("finish the install");
    assert_eq!(versions(&data, "fast"), ["v2"]);
    assert!(!first.root.exists());
    assert_eq!(builds::installed(&data, &fast()), Some(second.clone()));

    // Killed after the record named the new version, before the old one was deleted.
    let old = fast_folder(&data).join("v1");
    fs::create_dir_all(old.join("files")).expect("a version left behind");
    assert_eq!(builds::installed(&data, &fast()), Some(second.clone()));
    install_quick(&data, &server, &fast(), &release).expect("install again");
    assert_eq!(versions(&data, "fast"), ["v2"]);
    assert_eq!(builds::installed(&data, &fast()), Some(second));
}

/// What a kill in the middle of a removal leaves: the build's record is gone, and of its version
/// the version's own record beside part of its files. The next install makes the version whole.
#[test]
fn a_version_half_removed_by_a_kill_is_made_whole_by_the_next_install() {
    let data = Scratch::new("half-removed");
    let first = install_version(&data, &fast(), "v1", V1_4_0);
    fs::remove_file(fast_folder(&data).join(".installed.json")).expect("the build's record");
    fs::remove_file(first.root.join("notes.txt")).expect("a file of the version");
    assert_eq!(builds::installed(&data, &fast()), None);

    let again = install_version(&data, &fast(), "v1", V1_4_0);
    assert_eq!(
        tree(&fast_folder(&data).join("v1/files")),
        expected(&[
            ("Fast v1", "folder"),
            ("Fast v1/bin", "folder"),
            ("Fast v1/bin/D3D12", "folder"),
            ("Fast v1/bin/D3D12/core.dll", "core"),
            ("Fast v1/bin/run.exe", "run v1"),
            ("Fast v1/notes.txt", "notes"),
        ])
    );
    assert_eq!(again, first);
    assert_eq!(builds::installed(&data, &fast()), Some(again));
}

/// What a kill during the download or unpacking left: the version in use is whole, the old or the
/// new one, and the next install completes and deletes the old one.
fn assert_survived(data: &Path, door: &Server, what: &str) {
    let found =
        builds::installed(data, &fast()).unwrap_or_else(|| panic!("{what}: no version in use"));
    let content = fs::read(found.root.join(EXECUTABLE)).expect("the executable in use");
    let expected = format!("run {}", found.version);
    assert_eq!(content, expected.as_bytes(), "{what}");
    assert!(
        ["v1", "v2"].contains(&found.version.as_str()),
        "{what}: {found:?}"
    );
    let archive = wrapped("v2");
    let release = release_at(door.address("fast.zip"), "v2", V1_4_0 + 1, &archive);
    let next = install_quick(data, door, &fast(), &release)
        .unwrap_or_else(|error| panic!("{what}: {error}"));
    assert_eq!(next, installed_as(data, "fast", "v2", V1_4_0 + 1), "{what}");
    assert_eq!(versions(data, "fast"), ["v2"], "{what}");
}

#[test]
fn killed_at_any_step_of_an_update_one_whole_version_is_in_use() {
    let server = Server::of(&wrapped("v2"));
    let mut kills = 0;
    loop {
        let data = Scratch::new("killed");
        install_version(&data, &fast(), "v1", V1_4_0);
        let mut other = child("engine::builds::tests::install::dies_at_an_event");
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
        assert!(output.status.code() != Some(101), "{output:?}");
        assert_survived(&data, &server, &format!("event {kills}"));
        kills += 1;
    }
    // A download of one piece, its check and five entries report more often than this.
    assert!(kills > 8, "{kills}");
}

#[test]
#[ignore = "started with its variables by the test above"]
fn dies_at_an_event() {
    let data = PathBuf::from(env::var(DATA).expect("set by the test that starts this one"));
    let door: std::net::SocketAddr = env::var(DOOR)
        .expect("set by the test that starts this one")
        .parse()
        .expect("an address");
    let mut left: u32 = env::var(EVENT)
        .expect("set by the test that starts this one")
        .parse()
        .expect("a number");
    let archive = wrapped("v2");
    let release = release_at(
        format!("http://{door}/fast.zip"),
        "v2",
        V1_4_0 + 1,
        &archive,
    );
    install_with(
        &Conduct::through(door),
        &data,
        &fast(),
        &release,
        &Cancel::default(),
        &mut |_| {
            if left == 0 {
                process::abort();
            }
            left -= 1;
        },
    )
    .expect("install to the end");
}

// The small disk is a mount of its own, made with `unshare` and `mount`, which Linux alone has.
#[cfg(target_os = "linux")]
const SMALL_DISK: u64 = 8 << 20;

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_leaves_the_version_before_in_use() {
    let data = Scratch::new("full");
    let script = format!(
        "mount -t tmpfs -o size={SMALL_DISK} sixstar-test \"${DATA}\" && exec \"$0\" \"$@\""
    );
    let program = child("engine::builds::tests::install::fills_a_small_disk");
    let mut command = Command::new("unshare");
    command
        .args(["--user", "--map-root-user", "--mount", "sh", "-c", &script])
        .arg(program.get_program())
        .args(program.get_args().collect::<Vec<&std::ffi::OsStr>>())
        .env(DATA, &*data);
    let output = output_within(&mut command, Duration::from_secs(60));
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started on a disk of its own by the test above"]
fn fills_a_small_disk() {
    let data = PathBuf::from(env::var(DATA).expect("set by the test that starts this one"));
    let before = install_version(&data, &fast(), "v1", V1_4_0);
    let untouched = |what: &str| {
        assert_eq!(
            builds::installed(&data, &fast()),
            Some(before.clone()),
            "{what}"
        );
        assert_eq!(
            fs::read(before.root.join(EXECUTABLE)).expect("the version before"),
            b"run v1",
            "{what}"
        );
        assert_eq!(versions(&data, "fast"), ["v1"], "{what}");
    };

    // The disk fills up while unpacking: the archive is small, its content is not.
    let zeros = vec![0; 20 << 20];
    let archive = zip_of(&[("bin/run.exe", b"run v2", true), ("zeros", &zeros, false)]);
    let server = Server::of(&archive);
    let release = release_at(server.address("fast.zip"), "v2", V1_4_0 + 1, &archive);
    let result = install_quick(&data, &server, &fast(), &release);
    assert!(is_disk_full(&result), "{result:?}");
    untouched("a disk that fills up while unpacking");

    // The disk fills up during the download, which is larger than a page of the disk.
    let mut state = 1_u32;
    let noise: Vec<u8> = std::iter::repeat_with(|| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state.to_be_bytes()[0]
    })
    .take(1 << 20)
    .collect();
    let content = zip_of(&[("bin/run.exe", b"run v3", true), ("noise", &noise, false)]);
    let (fills, served) = (data.join("filler"), content.clone());
    let server = Server::start(move |_, _, stream| {
        head(
            stream,
            "200 OK",
            &format!("Content-Length: {}\r\n", served.len()),
        )?;
        stream.write_all(&served[..served.len() / 2])?;
        {
            let mut filler = fs::File::create(&fills)?;
            while filler.write_all(&[0; 4096]).is_ok() {}
        }
        stream.write_all(&served[served.len() / 2..])
    });
    let release = release_at(server.address("fast.zip"), "v3", V1_4_0 + 2, &content);
    let result = install_quick(&data, &server, &fast(), &release);
    assert!(is_disk_full(&result), "{result:?}");
    untouched("a disk that fills up during the download");
}

#[cfg(target_os = "linux")]
fn is_disk_full(result: &Result<Installed, InstallError>) -> bool {
    matches!(result, Err(InstallError::Fetch { source, .. }) if matches!(**source, FetchError::DiskFull { .. }))
}
