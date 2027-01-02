//! Which release and which archive a lookup finds, and what a failing repository leaves.

use std::net::TcpListener;

use super::*;
use crate::engine::fetch::Asset;
use crate::engine::list::Lists;

/// `2026-12-13T03:38:44Z` and the others below, as Python's `datetime.fromisoformat(..)
/// .timestamp()` counts them.
const V1_4_0: u64 = 1_797_133_124;
const V4_8: u64 = 1_797_206_521;

#[test]
fn the_newest_release_that_is_no_test_release_is_found_on_github_and_forgejo() {
    let forge = Forge::start();
    // GitHub lists the newest first.
    let on_github = "https://github.com/maker/fast";
    let zip = forge.address("/files/fast-win64.zip");
    let github = json!([
        release(
            "v1.4.1-pre.1",
            true,
            "2026-12-15T21:37:43Z",
            &[("fast-win64.zip", 9, zip.clone())]
        ),
        release(
            "v1.4.0",
            false,
            "2026-12-13T03:38:44.250Z",
            &[
                ("SHA256SUMS.txt", 88, forge.address("/files/sums")),
                ("fast-win64.zip", 12_385_730, zip.clone()),
            ]
        ),
        release(
            "v1.3.0",
            false,
            "2026-12-11T19:04:15Z",
            &[("fast-win64.zip", 5, zip.clone())]
        ),
    ]);
    forge.put(&releases_path(on_github), Answer::Body(github.to_string()));
    // A Forgejo writes times with the server's offset, and its order is not the dates'.
    let on_forgejo = "https://git.forge.example/other/Fast-Two";
    let forgejo = json!([
        release(
            "V4.7",
            false,
            "2026-12-12T23:30:00-02:00",
            &[("FastTwoV4.7.zip", 7, zip.clone())]
        ),
        release(
            "V4.8",
            false,
            "2026-12-14T01:02:01+01:00",
            &[("FastTwoV4.8.zip", 235_390_282, zip.clone())]
        ),
        release(
            "V4.9-rc.1",
            true,
            "2026-12-16T01:11:11Z",
            &[("FastTwoV4.9.zip", 8, zip.clone())]
        ),
    ]);
    forge.put(
        &releases_path(on_forgejo),
        Answer::Body(forgejo.to_string()),
    );

    let mut newest = Newest::default();
    let fast = build("fast", on_github, "fast.exe");
    let found = newest
        .look_up_with(&forge.pace(), &fast, &Cancel::default())
        .expect("a release on GitHub")
        .clone();
    assert_eq!(
        found,
        Release {
            version: "v1.4.0".to_owned(),
            published: V1_4_0,
            fraction: "25".into(),
            asset: "fast-win64.zip".to_owned(),
            size: 12_385_730,
            source: Source::of(&fast).key(),
            download: Download::Single(zip.clone()),
            sums: Some(Sums {
                list: Asset {
                    address: forge.address("/files/sums"),
                    size: 88,
                },
                archive: "fast-win64.zip".to_owned(),
            }),
            archive: Archive::Zip,
        }
    );
    let two = build("two", on_forgejo, "bin/two.exe");
    let found = newest
        .look_up_with(&forge.pace(), &two, &Cancel::default())
        .expect("a release on a Forgejo")
        .clone();
    assert_eq!(
        found,
        Release {
            version: "V4.8".to_owned(),
            published: V4_8,
            fraction: String::new(),
            asset: "FastTwoV4.8.zip".to_owned(),
            size: 235_390_282,
            source: Source::of(&two).key(),
            download: Download::Single(zip),
            sums: None,
            archive: Archive::Zip,
        }
    );
    assert_eq!(
        forge.asked(),
        [
            "/api.github.com/repos/maker/fast/releases",
            "/git.forge.example/api/v1/repos/other/Fast-Two/releases",
        ]
    );
    assert_eq!(
        newest.get("fast").map(|kept| kept.version.as_str()),
        Some("v1.4.0")
    );
    assert_eq!(
        newest.get("two").map(|kept| kept.version.as_str()),
        Some("V4.8")
    );
}

fn installed_at(version: &str, published: u64) -> Installed {
    Installed {
        source: [2; 32].into(),
        id: "fast".to_owned(),
        version: version.to_owned(),
        published,
        fraction: String::new(),
        sha256: [3; 32].into(),
        root: PathBuf::from("files"),
        executable: PathBuf::from("fast.exe"),
        damaged: false,
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: Engine::Larp,
    }
}

#[test]
fn a_release_newer_than_the_installed_version_is_offered_with_its_version_and_size() {
    let release = Release {
        version: "v1.4.0".to_owned(),
        published: V1_4_0,
        fraction: String::new(),
        asset: "fast-win64.zip".to_owned(),
        size: 12_385_730,
        source: [2; 32].into(),
        download: Download::Single("https://example.org/fast-win64.zip".to_owned()),
        sums: None,
        archive: Archive::Zip,
    };
    let offered = Some(Offer {
        version: "v1.4.0".to_owned(),
        size: 12_385_730,
        changed: false,
    });
    assert_eq!(offer(&release, None), offered, "nothing installed");
    assert_eq!(
        offer(&release, Some(&installed_at("v1.3.0", V1_4_0 - 1))),
        offered,
        "an older version"
    );
    assert_eq!(
        offer(&release, Some(&installed_at("v1.4.0", V1_4_0))),
        None,
        "the same version"
    );
    let mut damaged = installed_at("v1.4.0", V1_4_0);
    damaged.damaged = true;
    assert_eq!(
        offer(&release, Some(&damaged)),
        offered,
        "the same version damaged: a fresh install repairs it"
    );
    assert_eq!(
        offer(&release, Some(&installed_at("v1.3.9", V1_4_0))),
        None,
        "another version of the same moment"
    );
    assert_eq!(
        offer(&release, Some(&installed_at("v1.5.0", V1_4_0 + 1))),
        None,
        "a newer version whose release was taken down"
    );
}

#[test]
fn a_repository_that_fails_leaves_the_release_found_before_with_a_reason() {
    let forge = Forge::start();
    let repository = "https://example.org/maker/fast";
    let path = releases_path(repository);
    let list = json!([release(
        "v1.4.0",
        false,
        "2026-12-13T03:38:44Z",
        &[("fast-win64.zip", 9, forge.address("/files/fast.zip"))]
    )]);
    forge.put(&path, Answer::Body(list.to_string()));
    let fast = build("fast", repository, "fast.exe");
    let mut newest = Newest::default();
    let first = newest
        .look_up_with(&forge.pace(), &fast, &Cancel::default())
        .expect("the first lookup")
        .clone();
    let address = format!("http://{}{path}", forge.server.door);
    let kept = |newest: &Newest, what: &str| {
        assert_eq!(newest.get("fast"), Some(&first), "{what}");
    };

    forge.put(&path, Answer::Status(404));
    let error = newest.look_up_with(&forge.pace(), &fast, &Cancel::default());
    assert!(
        matches!(&error, Err(LookupError::Status { address: at, status: 404 }) if *at == address),
        "{error:?}"
    );
    kept(&newest, "404");

    for rubbish in [
        "<html>gone</html>",
        "{\"message\": \"Not Found\"}",
        "[{\"tag\": 1}]",
    ] {
        forge.put(&path, Answer::Body(rubbish.to_owned()));
        let error = newest.look_up_with(&forge.pace(), &fast, &Cancel::default());
        assert!(
            matches!(&error, Err(LookupError::Unreadable { address: at, .. }) if *at == address),
            "{rubbish}: {error:?}"
        );
        kept(&newest, rubbish);
    }

    forge.put(
        &path,
        Answer::Late(Duration::from_secs(5), list.to_string()),
    );
    let impatient = Pace {
        answer: Duration::from_millis(300),
        ..forge.pace()
    };
    let started = Instant::now();
    let error = newest.look_up_with(&impatient, &fast, &Cancel::default());
    assert!(
        matches!(&error, Err(LookupError::Slow { address: at, limit: 300 }) if *at == address),
        "{error:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    kept(&newest, "a slow answer");

    let closed = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let gone = closed.local_addr().expect("the local address");
    drop(closed);
    let unreachable = Pace {
        door: Some(gone),
        ..forge.pace()
    };
    let error = newest.look_up_with(&unreachable, &fast, &Cancel::default());
    assert!(
        matches!(&error, Err(LookupError::NoConnection { .. })),
        "{error:?}"
    );
    kept(&newest, "an unreachable repository");
}

/// The release list of one release with these assets, each of 9 bytes.
fn with_assets(forge: &Forge, repository: &str, names: &[&str]) -> Result<Release, LookupError> {
    let assets: Vec<(&str, u64, String)> = names
        .iter()
        .map(|&name| (name, 9, forge.address(&format!("/files/{name}"))))
        .collect();
    let list = json!([release("v0.7.7", false, "2026-12-13T03:38:44Z", &assets)]);
    forge.put(&releases_path(repository), Answer::Body(list.to_string()));
    let fast = build("fast", repository, "fast.exe");
    Newest::default()
        .look_up_with(&forge.pace(), &fast, &Cancel::default())
        .cloned()
}

#[test]
fn the_package_is_the_releases_one_archive_whatever_its_maker_names_it() {
    let forge = Forge::start();
    let repository = "https://example.org/maker/fast";
    for (names, chosen, archive) in [
        (
            &[
                "SHA256SUMS.txt",
                "Fast-Setup.exe",
                "fast-portable-0.7.7.zip",
            ][..],
            "fast-portable-0.7.7.zip",
            Archive::Zip,
        ),
        (
            &[
                "fast-0.7.7-src.tar.gz",
                "Fast-Source.zip",
                "fast-linux-x86_64.tar.gz",
                "fast-macos.zip",
                "FAST-WIN64.ZIP",
                "fast.sha256",
            ][..],
            "FAST-WIN64.ZIP",
            Archive::Zip,
        ),
        (
            &["fast.tar.zst", "notes.md"][..],
            "fast.tar.zst",
            Archive::TarZst,
        ),
        (&["fast.tgz"][..], "fast.tgz", Archive::TarGz),
        (&["fast.tar.xz"][..], "fast.tar.xz", Archive::TarXz),
        (&["fast.tar"][..], "fast.tar", Archive::Tar),
    ] {
        let found = with_assets(&forge, repository, names)
            .unwrap_or_else(|error| panic!("{names:?}: {error}"));
        assert_eq!(
            (found.asset.as_str(), found.archive),
            (chosen, archive),
            "{names:?}"
        );
        assert_eq!(
            found.download,
            Download::Single(forge.address(&format!("/files/{chosen}")))
        );
    }

    let none = with_assets(
        &forge,
        repository,
        &["Fast-Setup.exe", "SHA256SUMS.txt", "fast.7z"],
    );
    assert_eq!(
        none.map_err(|error| error.to_string()),
        Err(format!(
            "the release \"v0.7.7\" of {repository} has no archive"
        ))
    );
    let two = with_assets(
        &forge,
        repository,
        &["fast-a.zip", "SHA256SUMS.txt", "fast-b.tar.gz"],
    );
    assert_eq!(
        two.map_err(|error| error.to_string()),
        Err(format!(
            "the release \"v0.7.7\" of {repository} has more than one archive: [\"fast-a.zip\", \"fast-b.tar.gz\"]"
        ))
    );
    // The window names the build beside the release, both as the refusal carries them.
    let named = |names: &[&str]| match with_assets(&forge, repository, names) {
        Err(
            LookupError::NoArchive { build, version, .. }
            | LookupError::SeveralArchives { build, version, .. },
        ) => Some((build, version)),
        Ok(_) | Err(_) => None,
    };
    let fast = Some(("Fast build".to_owned(), "v0.7.7".to_owned()));
    assert_eq!(named(&["Fast-Setup.exe"]), fast);
    assert_eq!(named(&["fast-a.zip", "fast-b.tar.gz"]), fast);
    // A lookup downloads nothing: only the release list was asked for.
    let list = releases_path(repository);
    assert!(
        forge.asked().iter().all(|path| *path == list),
        "{:?}",
        forge.asked()
    );
}

/// One archive beside lists of sums of these sizes, looked up after a release without a list was
/// on offer.
#[test]
fn a_list_of_sums_that_cannot_be_the_makers_one_list_withdraws_the_release() {
    let forge = Forge::start();
    let repository = "https://example.org/maker/fast";
    let path = releases_path(repository);
    let fast = build("fast", repository, "fast.exe");
    for (sizes, usable) in [
        (&[1][..], true),
        (&[1_048_576], true),
        (&[0], false),
        (&[1_048_577], false),
        (&[88, 88], false),
    ] {
        let mut newest = Newest::default();
        let mut look_up = |sizes: &[u64]| {
            let mut assets = vec![("fast.zip", 9, forge.address("/files/fast.zip"))];
            for &size in sizes {
                assets.push(("SHA256SUMS.txt", size, forge.address("/files/sums")));
            }
            let list = json!([release("v1", false, "2026-12-13T03:38:44Z", &assets)]);
            forge.put(&path, Answer::Body(list.to_string()));
            newest
                .look_up_with(&forge.pace(), &fast, &Cancel::default())
                .cloned()
        };
        let without = look_up(&[]).expect("a release without a list");
        assert_eq!(without.sums, None);
        let found = look_up(sizes);
        if usable {
            let found = found.unwrap_or_else(|error| panic!("{sizes:?}: {error}"));
            assert_eq!(
                found.sums.map(|sums| sums.list.size),
                sizes.first().copied()
            );
            // The list is no part of the source the person agreed to.
            assert_eq!(found.source, without.source);
        } else {
            assert_eq!(
                found.map_err(|error| error.to_string()),
                Err(format!(
                    "http://{}{path} sent no release list: the release \"v1\" has no single \
                     SHA256SUMS.txt of 1 to 1048576 bytes",
                    forge.server.door
                )),
                "{sizes:?}"
            );
            assert_eq!(newest.get("fast"), None, "{sizes:?}");
        }
    }
}

#[test]
fn a_release_list_with_nothing_usable_is_refused_with_its_reason() {
    let forge = Forge::start();
    let repository = "https://example.org/maker/fast";
    let path = releases_path(repository);
    let address = format!("http://{}{path}", forge.server.door);
    let zip = || vec![("fast.zip", 9, forge.address("/files/fast.zip"))];
    let mut undated = release("v1", false, "2026-12-13T03:38:44Z", &zip());
    undated["published_at"] = Value::Null;
    let misdated = release("v1", false, "13.12.2026 03:38:44", &zip());
    for (what, list, reason) in [
        (
            "test releases alone",
            json!([release("v2-rc.1", true, "2026-12-15T21:37:43Z", &zip())]),
            format!("{repository} has no release that is not a test release"),
        ),
        (
            "no release at all",
            json!([]),
            format!("{repository} has no release that is not a test release"),
        ),
        (
            "a tag that leads elsewhere",
            json!([release("../v1", false, "2026-12-13T03:38:44Z", &zip())]),
            format!("the release \"../v1\" of {repository} cannot be a folder name"),
        ),
        (
            "an empty archive",
            json!([release(
                "v1",
                false,
                "2026-12-13T03:38:44Z",
                &[("fast.zip", 0, forge.address("/files/fast.zip"))]
            )]),
            format!("{address} sent no release list: the archive \"fast.zip\" has 0 bytes"),
        ),
        (
            "a release without a date",
            json!([undated]),
            format!("{address} sent no release list: the release \"v1\" has no date"),
        ),
        (
            "a date of another form",
            json!([misdated]),
            format!("{address} sent no release list: the release \"v1\" has no date"),
        ),
    ] {
        forge.put(&path, Answer::Body(list.to_string()));
        let fast = build("fast", repository, "fast.exe");
        let mut newest = Newest::default();
        let error = newest
            .look_up_with(&forge.pace(), &fast, &Cancel::default())
            .map(|found| found.version.clone());
        assert_eq!(
            error.map_err(|error| error.to_string()),
            Err(reason),
            "{what}"
        );
        assert_eq!(newest.get("fast"), None, "{what}");
    }

    // GitHub's own host, written in capitals, is still GitHub.
    let on_github = "https://GitHub.com/maker/fast";
    let list = json!([release("v1", false, "2026-12-13T03:38:44Z", &zip())]);
    forge.put(
        "/api.github.com/repos/maker/fast/releases",
        Answer::Body(list.to_string()),
    );
    let fast = build("fast", on_github, "fast.exe");
    let found = Newest::default()
        .look_up_with(&forge.pace(), &fast, &Cancel::default())
        .map(|found| found.version.clone());
    assert_eq!(
        found.map_err(|error| error.to_string()),
        Ok("v1".to_owned())
    );
}

/// The builds of a list whose `builds` are these entries, read by the list's own reader.
fn listed(builds: Value) -> Vec<Build> {
    // The public key of the format the list is read with; the reader checks no signature here.
    const KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
    let mut list: Value = serde_json::from_str(include_str!("../../src/engine/list/built-in.json"))
        .expect("the built-in list");
    list["builds"] = builds;
    let lists = Lists::open_from(Path::new("/nonexistent"), KEY, &list.to_string())
        .expect("a list that reads");
    lists.current().builds.clone()
}

#[test]
fn a_list_that_moves_a_builds_repository_moves_its_next_lookup() {
    let forge = Forge::start();
    let entry = |repository: &str| {
        json!([{
            "id": "fast",
            "name": "Fast build",
            "line": "A larp fork made for speed.",
            "repository": repository,
            "executable": "fast.exe",
            "systems": ["linux"],
        }])
    };
    let mut newest = Newest::default();
    for (repository, version) in [
        ("https://example.org/maker/fast", "v1"),
        ("https://mirror.example/someone/fast-copy", "v2"),
        ("https://github.com/maker/fast", "v3"),
    ] {
        let list = json!([release(
            version,
            false,
            "2026-12-13T03:38:44Z",
            &[("fast.zip", 9, forge.address("/files/fast.zip"))]
        )]);
        forge.put(&releases_path(repository), Answer::Body(list.to_string()));
        let builds = listed(entry(repository));
        let [fast] = builds.as_slice() else {
            panic!("{builds:?}");
        };
        let found = newest
            .look_up_with(&forge.pace(), fast, &Cancel::default())
            .expect("a release");
        assert_eq!(found.version, version);
    }
    assert_eq!(
        forge.asked(),
        [
            "/example.org/api/v1/repos/maker/fast/releases",
            "/mirror.example/api/v1/repos/someone/fast-copy/releases",
            "/api.github.com/repos/maker/fast/releases",
        ]
    );
}

/// A proxy named by its local name serves the release list of a build from the signed list: no
/// address check of ours stands between that build and the proxy.
#[test]
fn a_listed_build_is_looked_up_through_a_proxy_named_locally() {
    let forge = Forge::start();
    let fast = build("fast", "https://forge.example/maker/fast", "fast.exe");
    let zip = forge.address("/files/fast-win64.zip");
    let list = json!([release(
        "v1.4.0",
        false,
        "2026-12-13T03:38:44Z",
        &[("fast-win64.zip", 9, zip)]
    )]);
    let body = list.to_string();
    let proxy = Server::start(move |_, _, stream| {
        head(
            stream,
            "200 OK",
            &format!("Content-Length: {}\r\n", body.len()),
        )?;
        stream.write_all(body.as_bytes())
    });
    let pace = Pace {
        proxy: Some(crate::engine::fetch::Proxy::by_hand(
            &format!("http://localhost:{}", proxy.door.port()),
            None,
        )),
        ..forge.pace()
    };
    let found = Newest::default()
        .look_up_with(&pace, &fast, &Cancel::default())
        .expect("the lookup through the proxy")
        .clone();
    assert_eq!(found.version, "v1.4.0");
    let asked = proxy.requests();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        asked[0].all.starts_with("GET http://"),
        "{:?}",
        asked[0].all
    );
    assert!(
        forge.asked().is_empty(),
        "the stand-in repository was not asked"
    );
}

/// Thirty test releases fill a page's worth; a stable release on the next page is still found,
/// on GitHub and on Forgejo alike.
#[test]
fn a_stable_release_behind_a_full_page_of_test_releases_is_found() {
    for repository in [
        "https://github.com/maker/fast",
        "https://forge.example/maker/fast",
    ] {
        let forge = Forge::start();
        let first = releases_path(repository);
        let tests: Vec<Value> = (0..30)
            .map(|index| {
                release(
                    &format!("v2-pre.{index}"),
                    true,
                    &format!("2027-01-{:02}T00:00:00Z", index + 1),
                    &[],
                )
            })
            .collect();
        forge.put(&first, Answer::Body(Value::Array(tests).to_string()));
        let zip = forge.address("/files/fast-win64.zip");
        let stable = json!([release(
            "v1.4.0",
            false,
            "2026-12-13T03:38:44Z",
            &[("fast-win64.zip", 9, zip)]
        )]);
        forge.put(&format!("{first}?page=2"), Answer::Body(stable.to_string()));
        let fast = build("fast", repository, "fast.exe");
        let found = Newest::default()
            .look_up_with(&forge.pace(), &fast, &Cancel::default())
            .expect("a release on the next page")
            .clone();
        assert_eq!(found.version, "v1.4.0", "{repository}");
        assert_eq!(
            forge.asked(),
            vec![first.clone(), format!("{first}?page=2")],
            "{repository}"
        );
    }
}

#[test]
fn a_release_lookup_stops_after_a_fixed_number_of_pages() {
    let forge = Forge::start();
    let repository = "https://forge.example/maker/fast";
    let first = releases_path(repository);
    for page in 1..=10 {
        let path = if page == 1 {
            first.clone()
        } else {
            format!("{first}?page={page}")
        };
        let tests: Vec<Value> = (0..30)
            .map(|index| {
                release(
                    &format!("v2-pre.{page}.{index}"),
                    true,
                    "2027-01-01T00:00:00Z",
                    &[],
                )
            })
            .collect();
        forge.put(&path, Answer::Body(Value::Array(tests).to_string()));
    }
    let fast = build("fast", repository, "fast.exe");
    let mut newest = Newest::default();
    let error = newest.look_up_with(&forge.pace(), &fast, &Cancel::default());
    assert!(
        matches!(&error, Err(LookupError::NoRelease { .. })),
        "{error:?}"
    );
    let mut expected = vec![first.clone()];
    expected.extend((2..=10).map(|page| format!("{first}?page={page}")));
    assert_eq!(forge.asked(), expected);
}

/// One look-up has one answer's deadline over all its pages: two answers each within the
/// deadline together run past it. The half-second delay of each page is why this test takes
/// about a second.
#[test]
fn a_release_lookup_stops_at_one_deadline_over_all_its_pages() {
    let forge = Forge::start();
    let repository = "https://forge.example/maker/fast";
    let first = releases_path(repository);
    let tests: Vec<Value> = (0..30)
        .map(|index| {
            release(
                &format!("v2-pre.{index}"),
                true,
                &format!("2027-01-{:02}T00:00:00Z", index + 1),
                &[],
            )
        })
        .collect();
    forge.put(
        &first,
        Answer::Late(Duration::from_millis(500), Value::Array(tests).to_string()),
    );
    let second = format!("{first}?page=2");
    let zip = forge.address("/files/fast-win64.zip");
    let stable = json!([release(
        "v1.4.0",
        false,
        "2026-12-13T03:38:44Z",
        &[("fast-win64.zip", 9, zip)]
    )]);
    forge.put(
        &second,
        Answer::Late(Duration::from_millis(500), stable.to_string()),
    );
    let pace = Pace {
        answer: Duration::from_millis(900),
        ..forge.pace()
    };
    let fast = build("fast", repository, "fast.exe");
    let mut newest = Newest::default();
    let error = newest.look_up_with(&pace, &fast, &Cancel::default());
    let address = format!("http://{}{second}", forge.server.door);
    assert!(
        matches!(&error, Err(LookupError::Slow { address: at, limit: 900 }) if *at == address),
        "{error:?}"
    );
    assert_eq!(forge.asked(), [first, second]);
}
