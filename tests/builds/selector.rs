use super::*;
use crate::engine::fetch::Step;

const REPO: &str = "https://forge.example/maker/engine";
const DATE: &str = "2026-12-13T03:38:44Z";
const OLD: &str = "2026-12-11T19:04:15Z";
const NEW: &str = "2026-12-15T21:37:43Z";
const EXE: &str = "bin/run.exe";

fn engine() -> Build {
    Build {
        tag_prefix: Some("engine-".into()),
        archive_name: Some("pack-{tag}.zip".into()),
        ..build("fast", REPO, EXE)
    }
}

fn lookup(forge: &Forge, build: &Build, releases: &Value) -> Result<Release, LookupError> {
    let path = releases_path(&build.repository);
    forge.put(&path, Answer::Body(releases.to_string()));
    Newest::default()
        .look_up_with(&forge.pace(), build, &Cancel::default())
        .cloned()
}

#[test]
fn only_the_newest_engine_can_supply_the_exact_archive() {
    let forge = Forge::start();
    let selected = ("pack-engine-1.zip", 17, forge.address("/right"));
    let other = ("other.zip", 18, forge.address("/other"));
    let older = release(
        "engine-9",
        false,
        OLD,
        &[("pack-engine-9.zip", 5, forge.address("/old"))],
    );
    let mut draft = release("engine-3", false, NEW, &[]);
    draft["draft"] = json!(true);
    let preview = release("engine-2", true, NEW, &[]);
    let launcher = release(
        "launcher-engine-1",
        false,
        NEW,
        std::slice::from_ref(&other),
    );
    let mut assets = [other.clone(), selected.clone()];
    for _ in 0..2 {
        let newest = release("engine-1", false, DATE, &assets);
        let found = lookup(
            &forge,
            &engine(),
            &json!([launcher, older, draft, newest, preview]),
        )
        .unwrap();
        assert_eq!(
            (
                found.version.as_str(),
                found.published,
                found.asset.as_str(),
                found.size
            ),
            ("engine-1", 1_797_133_124, "pack-engine-1.zip", 17)
        );
        assert_eq!(found.download, Download::Single(forge.address("/right")));
        assets.reverse();
    }
    for broken in [vec![], vec![other], vec![selected.clone(), selected]] {
        let newest = release("engine-1", false, DATE, &broken);
        assert!(matches!(
            lookup(&forge, &engine(), &json!([newest, older])),
            Err(LookupError::NoArchive { version, .. } | LookupError::SeveralArchives { version, .. }) if version == "engine-1"
        ));
    }
    assert!(matches!(
        lookup(&forge, &engine(), &json!([launcher, draft, preview])),
        Err(LookupError::NoRelease { .. })
    ));
    let mut prefix = engine();
    prefix.archive_name = None;
    assert_eq!(
        lookup(&forge, &prefix, &json!([launcher, older]))
            .unwrap()
            .asset,
        "pack-engine-9.zip"
    );
    assert_eq!(forge.asked(), vec![releases_path(REPO); 7]);
}

#[test]
fn only_a_unique_latest_instant_can_replace_an_installed_release() {
    let forge = Forge::start();
    let data = Scratch::new("fractional");
    let build = build("fast", REPO, EXE);
    let archive = zip_of(&[(EXE, b"first", false)]);
    forge.put("/first", Answer::File(archive.clone()));
    let one = |tag: &str, date: &str, path: &str| {
        release(
            tag,
            false,
            date,
            &[("engine.zip", archive.len() as u64, forge.address(path))],
        )
    };
    let first = one("v9", "2026-12-13T03:38:44.250Z", "/first");
    let equal = one("v8", "2026-12-13T04:38:44.25+01:00", "/same");
    let later = one("v1", "2026-12-13T01:38:44.25000000001-02:00", "/newer");
    let older = one("v7", "2026-12-13T03:38:44.24999999999Z", "/older");
    let found = lookup(&forge, &build, &json!([first])).unwrap();
    let before = install_from(&data, &forge, &build, &found, &mut |_| {}).unwrap();
    let reopened = installed(&data, &build).unwrap();
    assert_eq!(reopened, before);
    for other in [&equal, &older] {
        let found = lookup(&forge, &build, &json!([other])).unwrap();
        assert_eq!(offer(&found, Some(&reopened)), None);
    }
    for releases in [
        json!([first, later]),
        json!([later, first]),
        json!([first, equal, later]),
        json!([later, equal, first]),
    ] {
        let found = lookup(&forge, &build, &releases).unwrap();
        assert_eq!(found.download, Download::Single(forge.address("/newer")));
        assert_eq!(
            offer(&found, Some(&reopened)),
            Some(Offer {
                version: "v1".into(),
                size: archive.len() as u64,
                changed: false,
            })
        );
    }
    // A release that is not offered ties with nothing.
    let series = Build {
        tag_prefix: Some("v".into()),
        ..build.clone()
    };
    let other_series = one("tool-1", "2026-12-13T03:38:44.25Z", "/tool");
    let mut draft = equal.clone();
    draft["draft"] = json!(true);
    let mut preview = equal.clone();
    preview["prerelease"] = json!(true);
    let found = lookup(
        &forge,
        &series,
        &json!([draft, other_series, first, preview]),
    )
    .unwrap();
    assert_eq!(found.version, "v9");
    let mut cache = Newest::default();
    for releases in [json!([first, older, equal]), json!([equal, first, older])] {
        forge.put(
            &releases_path(REPO),
            Answer::Body(json!([older]).to_string()),
        );
        cache
            .look_up_with(&forge.pace(), &build, &Cancel::default())
            .unwrap();
        forge.put(&releases_path(REPO), Answer::Body(releases.to_string()));
        assert!(matches!(
            cache.look_up_with(&forge.pace(), &build, &Cancel::default()),
            Err(LookupError::Unreadable { .. })
        ));
        assert_eq!(cache.get("fast"), None);
    }
    for date in [
        "2026-12-13T03:38:44.Z",
        "2026-12-13T03:38:44.2.5Z",
        "2026-12-13T03:38:44.aZ",
    ] {
        assert!(matches!(
            lookup(&forge, &build, &json!([one("v2", date, "/bad"), older])),
            Err(LookupError::Unreadable { .. })
        ));
    }
    assert_eq!(installed(&data, &build), Some(before));
}

fn split() -> Build {
    Build {
        archive_name: Some("engine.zip".into()),
        archive_parts: Some(2),
        ..engine()
    }
}

#[test]
fn the_selected_parts_form_exactly_one_contiguous_bounded_set() {
    let forge = Forge::start();
    let find = |names: &[(&str, u64)]| {
        let assets: Vec<_> = names
            .iter()
            .map(|&(name, size)| (name, size, forge.address(name)))
            .collect();
        lookup(
            &forge,
            &split(),
            &json!([release("engine-1", false, DATE, &assets)]),
        )
    };
    let first = ("engine.zip.001", 9);
    let last = ("engine.zip.002", 11);
    let extra = ("engine.zip.003", 1);
    for bad in [
        vec![last],
        vec![first],
        vec![first, extra],
        vec![first, last, extra],
        vec![first, last, last],
        vec![first, last, ("engine.zip.000", 5)],
        vec![first, last, ("engine.zip.03", 5)],
        vec![first, last, ("engine.zip", 20)],
        vec![first, (last.0, 0)],
        vec![first, (last.0, 9_999_999_992)],
        vec![first, (last.0, u64::MAX)],
        vec![first, last, ("SHA256SUMS.txt", 1_048_577)],
        vec![first, last, ("SHA256SUMS.txt", 1), ("SHA256SUMS.txt", 1)],
    ] {
        assert!(
            matches!(
                find(&bad),
                Err(LookupError::NoArchive { .. }
                    | LookupError::SeveralArchives { .. }
                    | LookupError::Unreadable { .. })
            ),
            "{bad:?}"
        );
    }
    let largest = find(&[(last.0, 9_999_999_991), first, ("other.zip", 111)]).unwrap();
    assert_eq!(
        (largest.asset.as_str(), largest.size),
        ("engine.zip", 10_000_000_000)
    );
    assert_eq!(forge.asked(), vec![releases_path(REPO); 14]);
}

fn install_from(
    data: &Path,
    forge: &Forge,
    build: &Build,
    release: &Release,
    report: &mut dyn FnMut(Progress),
) -> Result<Installed, InstallError> {
    install_with(
        &forge.conduct(),
        data,
        build,
        release,
        &Cancel::default(),
        report,
    )
}

#[test]
fn joined_bytes_are_checked_before_unpacking_when_the_maker_names_a_sum() {
    let archive = zip_of(&[(EXE, b"run", true)]);
    let mut digest = [0; 32];
    digest
        .copy_from_slice(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &archive).as_ref());
    let sum = Sha256::from(digest);
    let good = format!("{sum}  engine.zip\n");
    let wrong = format!("{}  engine.zip\n", "a".repeat(64));
    let other = format!("{}  other.zip\n", "b".repeat(64));
    let (first, last) = archive.split_at(19);
    for (case, sums) in [
        ("valid", Some(format!("{other}{good}"))),
        ("absent", None),
        ("unrelated", Some(other)),
        ("wrong", Some(wrong)),
        ("bad", Some("bad  engine.zip\n".into())),
        ("duplicate", Some(good.repeat(2))),
        ("corrupt", Some(good.clone())),
        ("short", Some(good.clone())),
        ("oversized", Some(good.clone())),
        ("cut", Some(good.clone())),
        ("interrupted", Some(good)),
    ] {
        let data = Scratch::new(case);
        let forge = Forge::start();
        forge.put("/one", Answer::File(first.to_vec()));
        let mut bytes = last.to_vec();
        match case {
            "short" => {
                bytes.pop();
            }
            "oversized" => bytes.push(0),
            "corrupt" => bytes[0] ^= 1,
            _ => {}
        }
        match case {
            "interrupted" => {}
            "cut" => forge.put("/two", Answer::Cut(bytes, 5)),
            _ => forge.put("/two", Answer::File(bytes)),
        }
        let mut assets = vec![
            ("engine.zip.002", last.len() as u64, forge.address("/two")),
            ("engine.zip.001", first.len() as u64, forge.address("/one")),
        ];
        if let Some(text) = sums {
            assets.push(("SHA256SUMS.txt", text.len() as u64, forge.address("/sums")));
            forge.put("/sums", Answer::Body(text));
        }
        let release = lookup(
            &forge,
            &split(),
            &json!([release("engine-1", false, DATE, &assets)]),
        )
        .unwrap();
        assert_eq!(release.size, archive.len() as u64);
        let mut shown = Vec::new();
        let result = install_from(&data, &forge, &split(), &release, &mut |p| shown.push(p));
        let loaded: Vec<_> = shown
            .iter()
            .filter(|p| matches!(p.step, Step::Downloading | Step::Waiting))
            .collect();
        assert!(loaded.iter().all(|p| p.total == release.size), "{case}");
        assert!(loaded.is_sorted_by_key(|p| p.done), "{case}: {loaded:?}");
        let mut steps: Vec<_> = shown.iter().map(|p| p.step).collect();
        steps.dedup();
        if matches!(case, "valid" | "absent" | "unrelated") {
            let found = result.unwrap();
            assert_eq!(fs::read(found.root.join(EXE)).unwrap(), b"run");
            assert_eq!(installed(&data, &split()), Some(found));
            assert_eq!(
                steps,
                [Step::Downloading, Step::Checking, Step::Unpacking],
                "{case}"
            );
            assert_eq!(loaded.last().unwrap().done, release.size);
            let mut requests = vec![releases_path(REPO)];
            if case != "absent" {
                requests.push("/sums".into());
            }
            requests.extend(["/one".to_owned(), "/two".to_owned()]);
            assert_eq!(forge.asked(), requests);
        } else {
            let Err(InstallError::Fetch { source, .. }) = result else {
                panic!("{case}: {result:?}");
            };
            assert!(
                match case {
                    "wrong" | "corrupt" => matches!(*source, FetchError::WrongSha256 { .. }),
                    "short" | "oversized" => matches!(*source, FetchError::WrongSize { .. }),
                    "cut" => matches!(*source, FetchError::Cut { .. }),
                    "interrupted" => matches!(*source, FetchError::Status { status: 404, .. }),
                    _ => matches!(*source, FetchError::Archive { .. }),
                },
                "{case}: {source:?}"
            );
            assert!(!steps.contains(&Step::Unpacking), "{case}");
            assert_eq!(installed(&data, &split()), None);
        }
    }
}

/// What a lookup finds for a release `v2` of one archive at `/new`, beside a list at `/sums` of
/// this many bytes.
#[cfg(target_os = "linux")]
fn listed_release(forge: &Forge, entry: &Build, archive: &[u8], list: Option<usize>) -> Release {
    let mut assets = vec![("build.zip", archive.len() as u64, forge.address("/new"))];
    if let Some(size) = list {
        assets.insert(0, ("SHA256SUMS.txt", size as u64, forge.address("/sums")));
    }
    lookup(forge, entry, &json!([release("v2", false, NEW, &assets)])).unwrap()
}

#[cfg(target_os = "linux")]
fn sum_of(bytes: &[u8]) -> Sha256 {
    let mut digest = [0; 32];
    digest.copy_from_slice(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes).as_ref());
    digest.into()
}

/// The bytes a person saw loaded only grow, and count the archive's alone.
#[cfg(target_os = "linux")]
fn assert_shows_the_archive_alone(shown: &[Progress], size: u64, case: &str) {
    let loaded: Vec<_> = shown
        .iter()
        .filter(|p| matches!(p.step, Step::Downloading | Step::Waiting))
        .collect();
    assert!(loaded.iter().all(|p| p.total == size), "{case}: {loaded:?}");
    assert!(loaded.is_sorted_by_key(|p| p.done), "{case}: {loaded:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn one_archive_is_checked_against_its_makers_list_before_it_is_unpacked() {
    #[derive(Clone, Copy, PartialEq)]
    enum Outcome {
        Installed,
        OtherDigest,
        BadList,
    }
    use Outcome::{BadList, Installed, OtherDigest};

    let archive = zip_of(&[(EXE, b"new", false)]);
    let sum = sum_of(&archive);
    let good = format!("{sum}  build.zip\n");
    let other = format!("{}  other.zip\n", "b".repeat(64));
    let text = |text: String| Some(text.into_bytes());
    for (case, list, outcome) in [
        ("named", text(format!("# sums\n\n{other}{good}")), Installed),
        ("marked", text(format!("{sum} *build.zip\r\n")), Installed),
        ("no list", None, Installed),
        ("unrelated", text(other), Installed),
        (
            "part of a name",
            text(good.replace("build", "a-build")),
            Installed,
        ),
        (
            "other digest",
            text(format!("{}  build.zip\n", "a".repeat(64))),
            OtherDigest,
        ),
        ("malformed", text("abc  build.zip\n".to_owned()), BadList),
        ("two lines", text(good.repeat(2)), BadList),
        (
            "no text",
            Some([good.as_bytes(), b"\xff\n"].concat()),
            BadList,
        ),
    ] {
        let data = Scratch::new("one-archive");
        let forge = Forge::start();
        let entry = build("fast", REPO, EXE);
        let old = zip_of(&[(EXE, b"old", false)]);
        let first = serve(&forge, &entry, "v1", OLD, &old);
        let before = install_from(&data, &forge, &entry, &first, &mut |_| {}).unwrap();
        forge.put("/new", Answer::File(archive.clone()));
        let size = list.as_ref().map(Vec::len);
        if let Some(bytes) = list {
            forge.put("/sums", Answer::File(bytes));
        }
        let found = listed_release(&forge, &entry, &archive, size);
        let looked = forge.asked().len();
        let mut shown = Vec::new();
        let result = install_from(&data, &forge, &entry, &found, &mut |p| shown.push(p));
        assert_shows_the_archive_alone(&shown, archive.len() as u64, case);
        let mut requests = Vec::new();
        if size.is_some() {
            requests.push("/sums");
        }
        if outcome != BadList {
            requests.push("/new");
        }
        assert_eq!(forge.asked()[looked..], requests, "{case}");
        let unpacked = shown.iter().any(|p| p.step == Step::Unpacking);
        assert_eq!(unpacked, outcome == Installed, "{case}");
        if outcome == Installed {
            assert_eq!(installed(&data, &entry), Some(result.unwrap()), "{case}");
            assert_eq!(fs::read(prepared(&data, &entry)).unwrap(), b"new", "{case}");
            continue;
        }
        let Err(InstallError::Fetch { source, .. }) = result else {
            panic!("{case}: {result:?}");
        };
        match *source {
            FetchError::WrongSha256 { found, .. } if outcome == OtherDigest => {
                assert_eq!(found, sum, "{case}");
            }
            FetchError::Archive { .. } if outcome == BadList => {}
            source => panic!("{case}: {source:?}"),
        }
        assert_eq!(installed(&data, &entry), Some(before), "{case}");
        assert_eq!(fs::read(prepared(&data, &entry)).unwrap(), b"old", "{case}");
    }
}

/// A list that did not arrive is no missing list, and neither it nor an archive refused for its
/// digest is in the way of the next try.
#[cfg(target_os = "linux")]
#[test]
fn a_list_not_delivered_or_an_archive_refused_for_it_is_mended_by_the_next_try() {
    let archive = zip_of(&[(EXE, b"new", false)]);
    let mut corrupt = archive.clone();
    corrupt[0] ^= 1;
    let list = format!("{}  build.zip\n", sum_of(&archive)).into_bytes();
    let whole = || Answer::File(list.clone());
    for (case, sums, first, asked) in [
        ("missing", Answer::Status(404), &archive, &["/sums"][..]),
        ("failing", Answer::Status(503), &archive, &["/sums"]),
        (
            "cut",
            Answer::Cut(list.clone(), 5),
            &archive,
            &["/sums", "/sums", "/sums"],
        ),
        ("corrupt", whole(), &corrupt, &["/sums", "/new"]),
    ] {
        let data = Scratch::new("list-retry");
        let forge = Forge::start();
        let entry = build("fast", REPO, EXE);
        forge.put("/sums", sums);
        forge.put("/new", Answer::File(first.clone()));
        let found = listed_release(&forge, &entry, &archive, Some(list.len()));
        let mut shown = Vec::new();
        let refused = install_from(&data, &forge, &entry, &found, &mut |p| shown.push(p));
        assert_shows_the_archive_alone(&shown, archive.len() as u64, case);
        let Err(InstallError::Fetch { source, .. }) = refused else {
            panic!("{case}: {refused:?}");
        };
        assert!(
            match case {
                "missing" => matches!(*source, FetchError::Status { status: 404, .. }),
                "failing" => matches!(*source, FetchError::Status { status: 503, .. }),
                "cut" => matches!(*source, FetchError::Cut { .. }),
                _ => matches!(*source, FetchError::WrongSha256 { .. }),
            },
            "{case}: {source:?}"
        );
        assert_eq!(forge.asked()[1..], *asked, "{case}");
        assert_eq!(installed(&data, &entry), None, "{case}");

        forge.put("/sums", whole());
        forge.put("/new", Answer::File(archive.clone()));
        let next = forge.asked().len();
        let mended = install_from(&data, &forge, &entry, &found, &mut |_| {}).unwrap();
        let requests: Vec<_> = forge.server.requests()[next..]
            .iter()
            .map(|request| (request.path.clone(), request.from))
            .collect();
        assert_eq!(
            requests,
            [("/sums".to_owned(), None), ("/new".to_owned(), None)],
            "{case}"
        );
        assert_eq!(fs::read(mended.root.join(EXE)).unwrap(), b"new", "{case}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_cut_archive_beside_a_list_resumes_and_shows_its_own_progress() {
    let archive = zip_of(&[(EXE, b"new", false)]);
    let list = format!("{}  build.zip\n", sum_of(&archive)).into_bytes();
    let cut = archive.len() / 2;
    let data = Scratch::new("list-resume");
    let forge = Forge::start();
    let entry = build("fast", REPO, EXE);
    forge.put("/sums", Answer::File(list.clone()));
    forge.put("/new", Answer::Cut(archive.clone(), cut));
    let found = listed_release(&forge, &entry, &archive, Some(list.len()));
    let cancel = Cancel::default();
    let stopped = install_with(&forge.conduct(), &data, &entry, &found, &cancel, &mut |p| {
        if p.step == Step::Waiting {
            assert_eq!(p.done, cut as u64);
            cancel.cancel();
        }
    });
    assert!(matches!(stopped, Err(InstallError::Cancelled)));

    forge.put("/new", Answer::File(archive.clone()));
    let mut shown = Vec::new();
    let resumed = install_from(&data, &forge, &entry, &found, &mut |p| shown.push(p)).unwrap();
    assert_shows_the_archive_alone(&shown, archive.len() as u64, "resumed");
    let requests: Vec<_> = forge.server.requests()[1..]
        .iter()
        .map(|request| (request.path.clone(), request.from))
        .collect();
    assert_eq!(
        requests,
        [
            ("/sums".to_owned(), None),
            ("/new".to_owned(), None),
            ("/sums".to_owned(), None),
            ("/new".to_owned(), Some(cut)),
        ]
    );
    assert_eq!(fs::read(resumed.root.join(EXE)).unwrap(), b"new");
}

#[cfg(target_os = "linux")]
#[test]
fn same_version_other_source_cannot_use_or_remove_the_previous_bytes() {
    let data = Scratch::new("source-change");
    let forge = Forge::start();
    let a = engine();
    let mut b = a.clone();
    b.repository = "https://forge.example/second/engine".into();
    let archive_a = zip_of(&[(EXE, b"A", false)]);
    let archive_b = zip_of(&[(EXE, b"B", false)]);
    assert_eq!(archive_a.len(), archive_b.len());
    let find = |build: &Build, bytes: &[u8]| {
        forge.put("/same", Answer::File(bytes.to_vec()));
        let assets = [(
            "pack-engine-1.zip",
            bytes.len() as u64,
            forge.address("/same"),
        )];
        lookup(
            &forge,
            build,
            &json!([release("engine-1", false, DATE, &assets)]),
        )
        .unwrap()
    };
    let sdl = data.join("sdl");
    fs::create_dir_all(&sdl).unwrap();
    fs::write(sdl.join("SDL3.dll"), "shared").unwrap();
    let saves = data.join("game/data");
    fs::create_dir_all(&saves).unwrap();
    fs::write(saves.join("slot"), "save").unwrap();
    let before = find(&a, &archive_a);
    let first = install_from(&data, &forge, &a, &before, &mut |_| {}).unwrap();
    let tools = Tools::find(&data).unwrap();
    let prepare = |found| crate::engine::setup::prepare_build_in(&tools, found, &sdl).unwrap();
    let old = prepare(&first);
    assert_eq!(fs::read(&old).unwrap(), b"A");
    assert_eq!(installed(&data, &b), None);
    let after = find(&b, &archive_b);
    let wrong = install_from(&data, &forge, &b, &before, &mut |_| {});
    assert!(matches!(wrong, Err(InstallError::Source { .. })));
    let cancel = Cancel::default();
    let stopped = install_with(&forge.conduct(), &data, &b, &after, &cancel, &mut |p| {
        if p.step == Step::Downloading && p.done > 0 {
            cancel.cancel();
        }
    });
    assert!(matches!(stopped, Err(InstallError::Cancelled)));
    assert_eq!(installed(&data, &b), None);
    assert_eq!(installed(&data, &a), Some(first.clone()));
    assert_eq!(forge.server.starts(), [0, 0, 0, 0]);
    let folder = data
        .join("tools")
        .join(maker_folder(&after.source.to_string()));
    let blocked = folder.join(".installed.json.new");
    fs::create_dir_all(&blocked).unwrap();
    assert!(matches!(
        install_from(&data, &forge, &b, &after, &mut |_| {}),
        Err(InstallError::File { .. })
    ));
    assert_eq!(installed(&data, &b), None);
    assert_eq!(fs::read(&old).unwrap(), b"A");
    fs::remove_dir(blocked).unwrap();
    let second = install_from(&data, &forge, &b, &after, &mut |_| {}).unwrap();
    let new = prepare(&second);
    assert_ne!(old, new);
    assert_eq!(fs::read(&new).unwrap(), b"B");
    assert_eq!(fs::read(&old).unwrap(), b"A");
    assert_eq!(installed(&data, &b), Some(second));
    remove_in(&data, &b).unwrap();
    assert_eq!(installed(&data, &b), None);
    assert!(!new.exists());
    assert_eq!(installed(&data, &a), Some(first));
    assert_eq!(fs::read(old).unwrap(), b"A");
    assert_eq!(fs::read(saves.join("slot")).unwrap(), b"save");
}

#[cfg(target_os = "linux")]
fn prepared(data: &Path, entry: &Build) -> PathBuf {
    let sdl = data.join("shared");
    fs::create_dir_all(&sdl).unwrap();
    fs::write(sdl.join("SDL3.dll"), b"shared").unwrap();
    let reopened = installed(data, entry).expect("the installation survived");
    let tools = Tools::find(data).unwrap();
    crate::engine::setup::prepare_build_in(&tools, &reopened, &sdl).unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn a_partial_archive_resumes_only_for_the_same_source_and_address() {
    let first = zip_of(&[(EXE, b"AAAA", false)]);
    let second = zip_of(&[(EXE, b"BBBB", false)]);
    assert_eq!(first.len(), second.len());
    let cut = first.len() / 2;
    assert_ne!(&first[..cut], &second[..cut]);
    for (case, change_repo, change_url) in [
        ("resume", false, false),
        ("repository", true, false),
        ("address", false, true),
    ] {
        let data = Scratch::new(case);
        let forge = Forge::start();
        let a = build("fast", REPO, EXE);
        let mut b = a.clone();
        if change_repo {
            b.repository = "https://forge.example/second/engine".into();
        }
        let path = "/same";
        let next = if change_url { "/changed" } else { path };
        let find = |entry, path| {
            let files = [("build.zip", first.len() as u64, forge.address(path))];
            lookup(&forge, entry, &json!([release("v1", false, DATE, &files)])).unwrap()
        };
        forge.put(path, Answer::Cut(first.clone(), cut));
        let old = find(&a, path);
        let cancel = Cancel::default();
        let result = install_with(&forge.conduct(), &data, &a, &old, &cancel, &mut |p| {
            if p.step == Step::Waiting {
                assert_eq!(p.done, cut as u64);
                cancel.cancel();
            }
        });
        assert!(matches!(result, Err(InstallError::Cancelled)));
        let partial = data
            .join("tools")
            .join(maker_folder(&old.source.to_string()))
            .join(".v1.work/download");
        assert_eq!(fs::read(&partial).unwrap(), &first[..cut]);
        assert_eq!(installed(&data, &a), None);
        let resume = !change_repo && !change_url;
        forge.put(
            next,
            Answer::File(if resume {
                first.clone()
            } else {
                second.clone()
            }),
        );
        let new = find(&b, next);
        install_from(&data, &forge, &b, &new, &mut |_| {}).unwrap();
        let requests = forge.server.requests();
        assert_eq!(
            forge.asked(),
            [
                releases_path(REPO),
                path.into(),
                releases_path(&b.repository),
                next.into()
            ]
        );
        assert_eq!(requests[3].from, resume.then_some(cut));
        assert_eq!(requests[3].if_range.as_deref(), resume.then_some("\"v1\""));
        assert_eq!(
            fs::read(prepared(&data, &b)).unwrap(),
            if resume { b"AAAA" } else { b"BBBB" }
        );
        if change_repo {
            assert_eq!(fs::read(partial).unwrap(), &first[..cut]);
            assert_eq!(installed(&data, &a), None);
        }
    }
}

#[test]
fn rejected_complete_bytes_are_not_a_resumable_download() {
    let archive = zip_of(&[(EXE, b"fixed", false)]);
    let entry = build("fast", REPO, EXE);
    for next in ["/same", "/changed"] {
        let data = Scratch::new("retry-rejected");
        let forge = Forge::start();
        let find = |path| {
            let files = [("build.zip", archive.len() as u64, forge.address(path))];
            lookup(&forge, &entry, &json!([release("v1", false, DATE, &files)])).unwrap()
        };
        forge.put("/same", Answer::File(vec![0; archive.len()]));
        let rejected = install_from(&data, &forge, &entry, &find("/same"), &mut |_| {});
        assert!(
            matches!(rejected, Err(InstallError::Fetch { source, .. }) if matches!(*source, FetchError::Archive { .. }))
        );
        assert_eq!(installed(&data, &entry), None);
        forge.put(next, Answer::File(archive.clone()));
        let fixed = install_from(&data, &forge, &entry, &find(next), &mut |_| {}).unwrap();
        assert_eq!(
            forge.asked(),
            [
                releases_path(REPO),
                "/same".into(),
                releases_path(REPO),
                next.into()
            ]
        );
        assert_eq!(forge.server.starts(), [0; 4]);
        assert_eq!(fs::read(fixed.root.join(EXE)).unwrap(), b"fixed");
        assert_eq!(installed(&data, &entry), Some(fixed));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn reinstalling_the_same_tag_publishes_the_record_and_its_whole_payload_together() {
    let data = Scratch::new("reinstall");
    let forge = Forge::start();
    let entry = build("fast", REPO, EXE);
    let save = data.join("game/data/slot");
    fs::create_dir_all(save.parent().unwrap()).unwrap();
    fs::write(&save, b"save").unwrap();
    let first = zip_of(&[(EXE, b"old", false), ("bin/old.dll", b"old lib", false)]);
    let next = zip_of(&[(EXE, b"new", false), ("bin/new.dll", b"new lib", false)]);
    let previous = serve(&forge, &entry, "v1", OLD, &first);
    let before = install_from(&data, &forge, &entry, &previous, &mut |_| {}).unwrap();
    let original = prepared(&data, &entry);
    let folder = data
        .join("tools")
        .join(maker_folder(&previous.source.to_string()));
    let record = fs::read(folder.join(INSTALLED)).unwrap();
    let intact = || {
        for _ in 0..2 {
            assert_eq!(installed(&data, &entry), Some(before.clone()));
            assert_eq!(fs::read(folder.join(INSTALLED)).unwrap(), record);
            assert_eq!(prepared(&data, &entry), original);
            assert_eq!(fs::read(&original).unwrap(), b"old");
            assert_eq!(
                fs::read(original.with_file_name("old.dll")).unwrap(),
                b"old lib"
            );
            assert!(!original.with_file_name("new.dll").is_symlink());
            assert_eq!(fs::read(&save).unwrap(), b"save");
        }
    };
    let missing = zip_of(&[("bin/wrong.exe", b"wrong", false)]);
    let twice = zip_of(&[(EXE, b"one", false), ("bin/bin/run.exe", b"two", false)]);
    for (bytes, duplicate) in [(&missing, false), (&twice, true)] {
        let bad = serve(&forge, &entry, "v1", DATE, bytes);
        let error = install_from(&data, &forge, &entry, &bad, &mut |_| {}).unwrap_err();
        assert!(matches!(
            (duplicate, error),
            (false, InstallError::NoExecutable { .. })
                | (true, InstallError::TwoExecutables { .. })
        ));
        intact();
    }
    let replacement = serve(&forge, &entry, "v1", DATE, &next);
    let cancel = Cancel::default();
    let stopped = install_with(
        &forge.conduct(),
        &data,
        &entry,
        &replacement,
        &cancel,
        &mut |p| {
            if p.step == Step::Unpacking && p.done == p.total {
                cancel.cancel();
            }
        },
    );
    assert!(matches!(stopped, Err(InstallError::Cancelled)));
    intact();
    let blocked = folder.join(INSTALLED_NEW);
    fs::create_dir_all(&blocked).unwrap();
    assert!(matches!(
        install_from(&data, &forge, &entry, &replacement, &mut |_| {}),
        Err(InstallError::File { .. })
    ));
    intact();
    fs::remove_dir(blocked).unwrap();
    let live = folder.join("v1");
    let kept = data.join("kept");
    copy_tree(&live, &kept);
    let new = install_from(&data, &forge, &entry, &replacement, &mut |_| {}).unwrap();
    // Killed after the record named the new files: the old ones and their links are still there.
    assert!(!live.exists());
    copy_tree(&kept, &live);
    assert_eq!(fs::read(&original).unwrap(), b"old");
    for _ in 0..2 {
        assert_eq!(installed(&data, &entry), Some(new.clone()));
        let exe = prepared(&data, &entry);
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(fs::read(exe.with_file_name("new.dll")).unwrap(), b"new lib");
        assert!(!exe.with_file_name("old.dll").is_symlink());
        assert_eq!(fs::read(&save).unwrap(), b"save");
    }
    assert_eq!(new.published, 1_797_133_124);
    // The next install clears what the kill left, and the same files stay where they are.
    let again = install_from(&data, &forge, &entry, &replacement, &mut |_| {}).unwrap();
    assert_eq!(again, new);
    assert!(!before.root.exists());
    assert_eq!(fs::read(prepared(&data, &entry)).unwrap(), b"new");
}

/// What a person puts into a start folder, through everything the Builds page can do to that build:
/// mods at both places the loader looks in, beside those that the release brings there itself, a
/// note, and a library with the name of one that a later package brings.
#[cfg(target_os = "linux")]
#[test]
fn a_persons_files_in_a_start_folder_outlive_every_change_of_the_build() {
    let data = Scratch::new("own-files");
    let forge = Forge::start();
    let entry = build("fast", REPO, EXE);
    let install = |version: &str, date: &str, files: &[Packed<'_>]| {
        let found = serve(&forge, &entry, version, date, &zip_of(files));
        install_from(&data, &forge, &entry, &found, &mut |_| {}).unwrap()
    };
    install(
        "v1",
        OLD,
        &[
            (EXE, b"old", false),
            ("bin/old.dll", b"old lib", false),
            ("bin/mods/base.asi", b"base 1", false),
            ("mods/top.asi", b"top 1", false),
        ],
    );
    let exe = prepared(&data, &entry);
    let first = exe.ancestors().nth(2).unwrap().to_owned();
    // What the game would load, by its place in the start folder.
    let loaded = || -> Vec<(String, Vec<u8>)> {
        let folders = ["bin/mods", "mods"].map(|place| (place, first.join(place)));
        let mut found: Vec<_> = folders
            .iter()
            .flat_map(|(place, folder)| {
                fs::read_dir(folder).unwrap().map(move |entry| {
                    let entry = entry.unwrap();
                    let name = entry.file_name().into_string().unwrap();
                    (format!("{place}/{name}"), fs::read(entry.path()).unwrap())
                })
            })
            .collect();
        found.sort_unstable();
        found
    };
    let expected = |files: &[(&str, &str)]| -> Vec<(String, Vec<u8>)> {
        files
            .iter()
            .map(|&(name, bytes)| (name.to_owned(), bytes.into()))
            .collect()
    };
    let brought = expected(&[("bin/mods/base.asi", "base 1"), ("mods/top.asi", "top 1")]);
    assert_eq!(loaded(), brought);
    let folders = first.parent().unwrap().to_owned();
    let names = || -> Vec<String> {
        tree(&folders)
            .into_keys()
            .filter(|k| !k.contains('/'))
            .collect()
    };
    let own = [
        ("bin/mods/own.asi", "own"),
        ("mods/high.asi", "high"),
        ("note.txt", "mine"),
        ("bin/taken.dll", "mine too"),
    ]
    .map(|(place, bytes)| (first.join(place), bytes));
    for (path, bytes) in &own {
        fs::write(path, bytes).unwrap();
    }
    let kept = || {
        for (path, bytes) in &own {
            assert_eq!(&fs::read_to_string(path).unwrap(), bytes);
        }
    };
    assert_eq!(prepared(&data, &entry), exe);
    kept();
    let all = expected(&[
        ("bin/mods/base.asi", "base 1"),
        ("bin/mods/own.asi", "own"),
        ("mods/high.asi", "high"),
        ("mods/top.asi", "top 1"),
    ]);
    assert_eq!(loaded(), all);

    // The same tag packed anew: the same folder starts it, with the person's files in it.
    install(
        "v1",
        DATE,
        &[
            (EXE, b"again", false),
            ("bin/new.dll", b"new lib", false),
            ("bin/taken.dll", b"the maker's", false),
            ("bin/mods/base.asi", b"base 2", false),
            ("bin/mods/more.asi", b"more 2", false),
            ("mods/next.asi", b"next 2", false),
        ],
    );
    kept();
    let all = expected(&[
        ("bin/mods/base.asi", "base 2"),
        ("bin/mods/more.asi", "more 2"),
        ("bin/mods/own.asi", "own"),
        ("mods/high.asi", "high"),
        ("mods/next.asi", "next 2"),
    ]);
    for _ in 0..2 {
        assert_eq!(prepared(&data, &entry), exe);
        assert_eq!(fs::read(&exe).unwrap(), b"again");
        let library = |name: &str| fs::read(exe.with_file_name(name)).ok();
        assert_eq!(library("new.dll").as_deref(), Some(&b"new lib"[..]));
        assert!(!exe.with_file_name("old.dll").is_symlink());
        assert_eq!(names(), ["v1"]);
        assert_eq!(loaded(), all);
        kept();
    }

    // Updates: the folder stays where it is, and one that holds links alone goes.
    for (version, date, bytes) in [
        ("v2", NEW, &b"second"[..]),
        ("v3", "2026-12-16T00:00:00Z", b"third"),
    ] {
        let updated = install(version, date, &[(EXE, bytes, false)]);
        assert_eq!(installed(&data, &entry), Some(updated));
        kept();
        let started = prepared(&data, &entry);
        assert_eq!(started, folders.join(version).join(EXE));
        assert_eq!(fs::read(started).unwrap(), bytes);
        assert_eq!(names(), ["v1", version]);
    }

    remove_in(&data, &entry).unwrap();
    assert_eq!(installed(&data, &entry), None);
    assert_eq!(names(), ["v1"]);
    kept();

    // Installed again after that, with other files under the old tag.
    install(
        "v1",
        OLD,
        &[
            (EXE, b"last", false),
            ("bin/last.dll", b"lib", false),
            ("bin/mods/base.asi", b"base 3", false),
        ],
    );
    assert_eq!(prepared(&data, &entry), exe);
    assert_eq!(fs::read(&exe).unwrap(), b"last");
    assert_eq!(fs::read(exe.with_file_name("last.dll")).unwrap(), b"lib");
    assert!(!exe.with_file_name("new.dll").is_symlink());
    kept();
    let all = expected(&[
        ("bin/mods/base.asi", "base 3"),
        ("bin/mods/own.asi", "own"),
        ("mods/high.asi", "high"),
    ]);
    assert_eq!(loaded(), all);

    // Without the person's files nothing is left of the build.
    for (path, _) in &own {
        fs::remove_file(path).unwrap();
    }
    remove_in(&data, &entry).unwrap();
    assert!(!folders.exists());
}

/// Links of a start folder led a person's files into the release itself, where they stay through
/// each update and removal, also when the same version comes back into that folder.
#[cfg(target_os = "linux")]
#[test]
fn a_persons_files_in_a_release_stay_when_that_release_goes() {
    for has_record in [true, false] {
        let data = Scratch::new("own-mods-in-a-release");
        let forge = Forge::start();
        let entry = build("fast", REPO, EXE);
        let install = |version: &str, date: &str| {
            let archive = zip_of(&[
                (EXE, version.as_bytes(), false),
                ("bin/mods/base.asi", b"the maker's", false),
                ("mods/top.asi", b"the maker's", false),
                ("notes.txt", b"the maker's", false),
            ]);
            let found = serve(&forge, &entry, version, date, &archive);
            install_from(&data, &forge, &entry, &found, &mut |_| {}).unwrap()
        };
        let first = install("v1", OLD);
        let maker = data
            .join("tools")
            .join(maker_folder(&first.source.to_string()));
        let record = maker.join("v1/record.json");
        let mut files = vec![
            ("bin/mods/own.asi", "own"),
            ("bin/mods/prefs/size.ini", "small"),
            ("mods/high.asi", "high"),
            ("bin/loose.txt", "in no mods folder"),
        ];
        for (place, bytes) in &files {
            let path = first.root.join(place);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let beside = maker.join("note.txt");
        fs::write(&beside, "beside the versions").unwrap();
        // An install of another version was cut off while it unpacked.
        let cut_off = maker.join(".v0.work");
        fs::create_dir_all(cut_off.join("new/files/bin")).unwrap();
        fs::write(cut_off.join("new/files").join(EXE), b"half").unwrap();
        // Without the record nothing says whose a file is, so the maker's stay as well.
        if !has_record {
            fs::write(&record, "{").unwrap();
            files.extend([
                (EXE, "v1"),
                ("bin/mods/base.asi", "the maker's"),
                ("mods/top.asi", "the maker's"),
                ("notes.txt", "the maker's"),
            ]);
        }
        files.sort_unstable();
        let left = |version: &str| -> Vec<(String, String)> {
            tree(&maker.join(version).join("files"))
                .into_iter()
                .filter(|(_, what)| what != "folder")
                .collect()
        };
        let files: Vec<_> = files
            .into_iter()
            .map(|(name, bytes)| (name.to_owned(), bytes.to_owned()))
            .collect();

        for (version, date) in [("v2", DATE), ("v3", NEW)] {
            let updated = install(version, date);
            assert_eq!(installed(&data, &entry), Some(updated));
            assert_eq!(left("v1"), files, "{version}");
            let started = fs::read_to_string(prepared(&data, &entry)).unwrap();
            assert_eq!(started, version);
        }
        assert!(!maker.join("v2").exists(), "nothing of theirs was in it");
        assert!(!cut_off.exists(), "this launcher's alone");
        remove_in(&data, &entry).unwrap();
        assert_eq!(installed(&data, &entry), None);
        assert!(!maker.join("v3").exists());
        assert_eq!(left("v1"), files, "removed");

        // The version whose folder they lie in comes back, and goes again.
        let again = install("v1", OLD);
        assert_eq!(installed(&data, &entry), Some(again));
        assert_eq!(fs::read(prepared(&data, &entry)).unwrap(), b"v1");
        assert_eq!(left(".kept-1@v1"), files, "installed again");
        remove_in(&data, &entry).unwrap();
        assert!(!maker.join("v1").exists());
        assert_eq!(left(".kept-1@v1"), files, "removed again");

        assert_eq!(fs::read(&beside).unwrap(), b"beside the versions");

        fs::remove_dir_all(maker.join(".kept-1@v1/files")).unwrap();
        fs::remove_file(beside).unwrap();
        remove_in(&data, &entry).unwrap();
        assert!(!maker.exists(), "nothing of theirs is left");
    }
}

/// While a release goes, a person's file comes into it before each step in turn, or the call ends
/// there. Theirs stays, and the next removal takes the rest and knows it from theirs. The release
/// goes for an update, for the same version once more, and for a package without its executable. It
/// takes seconds, because each step needs two installs of its own.
#[test]
fn a_release_goes_by_its_record_whatever_comes_between_two_steps() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::engine::fetch::fault;

    let maker_files: [Packed<'_>; 3] = [
        (EXE, b"the maker's", false),
        ("bin/mods/base.asi", b"the maker's", false),
        ("notes.txt", b"the maker's", false),
    ];
    for case in ["update", "again", "broken"] {
        for (is_killed, has_own) in [(false, false), (true, false), (true, true)] {
            if has_own && case == "broken" {
                continue; // Nothing is there before the package is.
            }
            for step in 0.. {
                let what = format!("{case}, killed {is_killed}, own {has_own}, step {step}");
                let data = Scratch::new("between-steps");
                let forge = Forge::start();
                let entry = build("fast", REPO, EXE);
                let install = |version: &str, date: &str, files: &[Packed<'_>]| {
                    let found = serve(&forge, &entry, version, date, &zip_of(files));
                    install_from(&data, &forge, &entry, &found, &mut |_| {})
                };
                let first = install("v1", OLD, &maker_files).unwrap();
                let maker = data
                    .join("tools")
                    .join(maker_folder(&first.source.to_string()));
                let (version, going, files) = match case {
                    "update" => ("v2", "v1", &maker_files[..]),
                    "again" => ("v1", "v1", &maker_files[..]),
                    _ => ("v2", "v2", &maker_files[1..]),
                };
                if case == "again" {
                    // As after a removal that was cut off.
                    fs::remove_file(maker.join(INSTALLED)).unwrap();
                }
                let own = maker.join(going).join("files/bin/mods/own.asi");
                if has_own {
                    fs::write(&own, b"own").unwrap();
                }
                let came = Rc::new(Cell::new(own.exists()));
                let reached = Rc::new(Cell::new(false));
                let act = {
                    let (came, reached) = (Rc::clone(&came), Rc::clone(&reached));
                    let mut now = 0;
                    move || {
                        let is_now = now == step;
                        now += 1;
                        if !is_now {
                            return Ok(());
                        }
                        reached.set(true);
                        if is_killed {
                            return Err(io::Error::other("cut off"));
                        }
                        came.set(fs::write(&own, b"own").is_ok());
                        Ok(())
                    }
                };
                fault::BEFORE.set(Some(Box::new(act)));
                let installed = install(version, DATE, files);
                fault::BEFORE.set(None);
                if !reached.get() {
                    // One step for each file at the least.
                    assert!(step >= files.len(), "{what}");
                    break;
                }
                match installed {
                    Ok(_) => assert_ne!(case, "broken", "{what}"),
                    Err(InstallError::NoExecutable { .. }) => assert_eq!(case, "broken", "{what}"),
                    Err(error) => assert!(is_killed && case == "again", "{what}: {error}"),
                }

                remove_in(&data, &entry).unwrap();
                let left = || -> Vec<String> {
                    let found = if maker.exists() {
                        tree(&maker)
                    } else {
                        BTreeMap::new()
                    };
                    let mut left = Vec::new();
                    for (name, content) in found {
                        let name = name.rsplit('/').next().unwrap();
                        if content != "folder" && name != "record.json" {
                            left.push(format!("{name}: {content}"));
                        }
                    }
                    left
                };
                let expected: &[&str] = if came.get() { &["own.asi: own"] } else { &[] };
                assert_eq!(left(), expected, "{what}");
                assert_eq!(maker.exists(), came.get(), "{what}");
            }
        }
    }
}

/// With a mod of the Mods page on, a person's file in the release's own `mods` stops the start by its
/// name, as one in the start folder does. With none on, or once it is moved out, the build starts.
#[cfg(target_os = "linux")]
#[test]
fn a_persons_file_in_a_releases_mods_stops_a_start_only_beside_a_mod_of_the_page() {
    use crate::engine::state::{Folders, State};

    for (wrapper, place) in [
        ("", "bin/mods/own.asi"),
        ("Fast/", "bin/mods/own.asi"),
        ("Fast/", "mods/own.asi"),
        ("", "bin/mods/prefs/own.asi"),
    ] {
        let root = Scratch::new("own-beside-a-mod");
        let forge = Forge::start();
        let entry = build("fast", REPO, EXE);
        fs::create_dir_all(root.join("original")).unwrap();
        fs::write(root.join("original/test.exe"), b"MZ").unwrap();
        let mut state = State::open(Folders {
            config: root.join("config"),
            data: root.join("data"),
        })
        .unwrap();
        state.settings_mut().game_folder = Some(root.join("original"));
        state.settings_mut().game_exe = Some(root.join("original/test.exe"));
        let data = state.judge().unwrap();
        let names = [
            EXE,
            "bin/mods/base.asi",
            "bin/mods/prefs/size.ini",
            "mods/top.asi",
        ]
        .map(|name| format!("{wrapper}{name}"));
        let files: Vec<Packed<'_>> = names
            .iter()
            .map(|name| (name.as_str(), &b"the maker's"[..], false))
            .collect();
        let found = serve(&forge, &entry, "v1", DATE, &zip_of(&files));
        let build = install_from(data.path(), &forge, &entry, &found, &mut |_| {}).unwrap();
        let exe = prepared(data.path(), &entry);
        let start = || {
            let tools = Tools::find(data.path()).unwrap();
            setup::prepare_build_in(&tools, &build, &data.path().join("shared"))
        };

        let source = root.join("one.asi");
        fs::write(&source, b"one").unwrap();
        let store = mods::inspect(&source)
            .unwrap()
            .import(&data, &Cancel::default())
            .unwrap();
        assert_eq!(start().unwrap(), exe, "the release's own mods are no one's");
        let own = build.root.join(place);
        fs::write(&own, b"own").unwrap();
        let is_named = || {
            let refused = start();
            assert!(
                matches!(&refused, Err(SetupError::Mods(mods::Error::Stray(path)))
                    if path.ends_with(place) && fs::read(path).unwrap() == b"own"),
                "{wrapper}{place}: {refused:?}"
            );
        };
        is_named();
        let off = mods::set_enabled(&data, &store.installed()[0], false).unwrap();
        assert_eq!(start().unwrap(), exe);
        let ready = exe.ancestors().nth(2).unwrap();
        assert_eq!(fs::read(ready.join(place)).unwrap(), b"own", "loaded");
        mods::set_enabled(&data, &off.installed()[0], true).unwrap();
        is_named();
        fs::rename(&own, root.join("own.asi")).unwrap();
        assert_eq!(start().unwrap(), exe);
        let one = exe.with_file_name("mods/one.asi");
        assert_eq!(fs::read(one).unwrap(), b"one");
        assert!(!ready.join(place).is_symlink(), "{wrapper}{place}");
    }
}

/// A call that leads the links of a start folder to a version installed again is cut off after some
/// of them, and the version comes once more, back into its first folder: no link stays on the one
/// that is gone.
#[cfg(target_os = "linux")]
#[test]
fn a_cut_off_change_of_the_links_and_one_more_install_leave_no_dead_link() {
    use std::os::unix::fs::symlink;

    for wrapper in ["", "Fast/"] {
        let data = Scratch::new("cut-off-links");
        let forge = Forge::start();
        let entry = build("fast", REPO, EXE);
        let install = |date: &str, bytes: &str, wrapper: &str| {
            let names = [EXE, "bin/lib.dll", "bin/mods/base.asi", "mods/top.asi"]
                .map(|name| format!("{wrapper}{name}"));
            let files: Vec<Packed<'_>> = names
                .iter()
                .map(|name| (name.as_str(), bytes.as_bytes(), false))
                .collect();
            let found = serve(&forge, &entry, "v1", date, &zip_of(&files));
            install_from(&data, &forge, &entry, &found, &mut |_| {}).unwrap()
        };
        install(OLD, "first", "");
        let exe = prepared(&data, &entry);
        let ready = exe.ancestors().nth(2).unwrap();
        fs::write(ready.join("note.txt"), b"mine").unwrap();
        fs::write(ready.join("bin/mods/own.asi"), b"own").unwrap();

        let second = install(DATE, "second", wrapper);
        let led = ["bin/lib.dll", "bin/mods/base.asi", "mods/top.asi"];
        for name in led {
            fs::remove_file(ready.join(name)).unwrap();
            symlink(second.root.join(name), ready.join(name)).unwrap();
        }
        let third = install(NEW, "third", "");
        assert_ne!(third.root, second.root);
        assert!(!second.root.exists());
        for _ in 0..2 {
            assert_eq!(prepared(&data, &entry), exe);
            for name in led.into_iter().chain([EXE]) {
                assert_eq!(
                    fs::read(ready.join(name)).unwrap(),
                    b"third",
                    "{wrapper}{name}"
                );
            }
            assert_eq!(fs::read(ready.join("note.txt")).unwrap(), b"mine");
            assert_eq!(fs::read(ready.join("bin/mods/own.asi")).unwrap(), b"own");
        }
    }
}

/// Behind a link at `tools` an install and a removal stay in the folder they found, and once the
/// link leads elsewhere nothing is published or deleted at either place.
#[cfg(target_os = "linux")]
#[test]
fn a_linked_tools_folder_keeps_an_install_and_a_removal_where_they_began() {
    use std::os::unix::fs::symlink;

    let data = Scratch::new("linked-tools");
    let forge = Forge::start();
    let entry = build("fast", REPO, EXE);
    let (place, other, link) = (data.join("place"), data.join("other"), data.join("tools"));
    fs::create_dir_all(&place).unwrap();
    fs::create_dir_all(&other).unwrap();
    symlink(&place, &link).unwrap();
    let old = serve(&forge, &entry, "v1", OLD, &zip_of(&[(EXE, b"old", false)]));
    let before = install_from(&data, &forge, &entry, &old, &mut |_| {}).unwrap();
    assert_eq!(installed(&data, &entry), Some(before.clone()));
    let folder = place.join(maker_folder(&old.source.to_string()));
    let files = folder.join("v1/files").join(EXE);
    assert_eq!(fs::read(&files).unwrap(), b"old");
    assert_eq!(fs::read(prepared(&data, &entry)).unwrap(), b"old");

    let record = fs::read(folder.join(INSTALLED)).unwrap();
    let next = serve(&forge, &entry, "v2", DATE, &zip_of(&[(EXE, b"new", false)]));
    let mut moved = false;
    let stopped = install_from(&data, &forge, &entry, &next, &mut |p| {
        if p.step == Step::Unpacking && !moved {
            moved = true;
            fs::remove_file(&link).unwrap();
            symlink(&other, &link).unwrap();
        }
    });
    assert!(moved);
    assert!(
        matches!(stopped, Err(InstallError::Tools(mods::Error::MovedTools))),
        "{stopped:?}"
    );
    assert_eq!(fs::read(folder.join(INSTALLED)).unwrap(), record);
    assert_eq!(fs::read(&files).unwrap(), b"old");
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0);

    fs::remove_file(&link).unwrap();
    symlink(&place, &link).unwrap();
    assert_eq!(installed(&data, &entry), Some(before));
    let after = install_from(&data, &forge, &entry, &next, &mut |_| {}).unwrap();
    assert_eq!(installed(&data, &entry), Some(after));
    assert!(!files.exists());
    assert_eq!(fs::read(prepared(&data, &entry)).unwrap(), b"new");
    remove_in(&data, &entry).unwrap();
    assert_eq!(installed(&data, &entry), None);
    assert!(!folder.exists());
    assert_eq!(fs::read_link(&link).unwrap(), place);
}

#[cfg(target_os = "linux")]
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn a_record_that_proves_no_installation_is_replaced_by_a_fresh_install() {
    let forge = Forge::start();
    let entry = build("fast", REPO, EXE);
    let archive = zip_of(&[(EXE, b"fresh", false)]);
    let release = serve(&forge, &entry, "v1", DATE, &archive);
    let good = |data: &Path| {
        let found = install_from(data, &forge, &entry, &release, &mut |_| {}).unwrap();
        assert_eq!(fs::read(found.root.join(EXE)).unwrap(), b"fresh");
        found
    };
    let data = Scratch::new("record");
    good(&data);
    let path = data
        .join("tools")
        .join(maker_folder(&release.source.to_string()))
        .join(INSTALLED);
    let record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let with = |pointer: &str, value: Value| {
        let mut changed = record.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        changed.to_string()
    };
    let mut newer = record.clone();
    newer["source"]["future"] = json!("series");
    for damaged in [
        r#"{"version":"v1","published":100}"#.to_owned(),
        String::new(),
        "{".to_owned(),
        newer.to_string(),
        with(
            "/source/repository",
            json!("https://forge.example/second/engine"),
        ),
        with("/version", json!("../v1")),
        with("/fraction", json!("50")),
        with("/fraction", json!("x")),
        with("/sha256", json!("0".repeat(64))),
    ] {
        fs::write(&path, &damaged).unwrap();
        assert_eq!(installed(&data, &entry), None, "{damaged}");
        let fresh = good(&data);
        assert_eq!(installed(&data, &entry), Some(fresh), "{damaged}");
    }
    fs::write(&path, "{").unwrap();
    remove_in(&data, &entry).unwrap();
    assert!(!path.exists());
}
