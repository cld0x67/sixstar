//! What a newer list brings, and which larp and Proton the start uses.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::engine::list::Recompile;

const DAY: Duration = Duration::from_hours(24);

/// The size of the launcher file the list names for this system.
fn launcher_size() -> u64 {
    #[cfg(target_os = "linux")]
    {
        120
    }
    #[cfg(target_os = "windows")]
    {
        90
    }
    #[cfg(target_os = "macos")]
    {
        130
    }
}

/// A list with a newer larp, Proton and launcher, a changed preset and two new fixes.
fn newer(serial: u64) -> Value {
    let mut newer = list(serial);
    newer["larp"] = json!([larp("v1.4.0", "full", 1500)]);
    newer["larp"][0]["test_build"] = true.into();
    newer["proton"] = json!({
        "version": "GE-Proton11-18",
        "files": [file("proton.tar.gz", "tar.gz", 2000), file("extra.tar.gz", "tar.gz", 500)],
    });
    newer["launcher"] = json!({
        "version": "99.0.0",
        "news": "Plays sooner.",
        "files": [
            { "system": "windows", "file": file("sixstar.zip", "zip", 90) },
            { "system": "linux", "file": file("sixstar-99.0.0.AppImage", "plain", 120) },
            { "system": "macos", "file": file("sixstar-99.0.0-macos.zip", "zip", 130) },
        ],
    });
    newer["presets"] = json!([preset("balanced", "1080p, textures softer.")]);
    newer["fixes"] = json!([
        fix("frame-generation"),
        fix("stream-budget"),
        fix("old-driver")
    ]);
    newer
}

fn offers_of_newer() -> Vec<Offer> {
    vec![
        Offer::Larp {
            from: "v1.3.1".to_owned(),
            to: "v1.4.0".to_owned(),
            shaders_compile_again: Recompile::Full,
            test_build: true,
            size: 1500,
        },
        Offer::Proton {
            from: "GE-Proton11-17".to_owned(),
            to: "GE-Proton11-18".to_owned(),
            size: 2500,
        },
        Offer::Launcher {
            from: env!("CARGO_PKG_VERSION").to_owned(),
            to: "99.0.0".to_owned(),
            news: "Plays sooner.".to_owned(),
            size: launcher_size(),
        },
    ]
}

fn versions(using: &Use) -> (Option<&str>, &str, Option<&str>, Option<&str>) {
    (
        using.larp.as_ref().map(|larp| larp.version.as_str()),
        using.proton.version.as_str(),
        using.before.larp.as_ref().map(|larp| larp.version.as_str()),
        using
            .before
            .proton
            .as_ref()
            .map(|proton| proton.version.as_str()),
    )
}

#[test]
fn a_newer_list_comes_back_as_facts_and_changes_no_version_by_itself() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    bench.updates.started().unwrap();
    host.put_list("sixstar.json", &newer(11), &bench.key);

    bench.updates.check_now();
    let Checked::New(news) = bench.checked() else {
        panic!("a newer list");
    };
    let expected = News {
        presets: true,
        fixes: 2,
        offers: offers_of_newer(),
    };
    assert_eq!(news, expected);
    assert_eq!(bench.updates.offers(), offers_of_newer());
    let using = bench.updates.for_start();
    assert_eq!(
        versions(&using),
        (Some("v1.3.1"), "GE-Proton11-17", None, None)
    );
}

#[test]
fn only_a_launcher_with_a_higher_plain_number_is_offered() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    let cases = [
        ("99.0.0-rc.1", false),
        ("0.0.9", false),
        (env!("CARGO_PKG_VERSION"), false),
        ("99", true),
        ("99.0.0", true),
    ];
    for (serial, (version, offered)) in (11..).zip(cases) {
        let mut launcher = list(serial);
        launcher["launcher"]["version"] = version.into();
        host.put_list("sixstar.json", &launcher, &bench.key);
        bench.updates.check_now();
        assert!(matches!(bench.checked(), Checked::New(_)), "{version}");
        let offers = bench.updates.offers();
        let expected = offered.then(|| Offer::Launcher {
            from: env!("CARGO_PKG_VERSION").to_owned(),
            to: version.to_owned(),
            news: "The first version.".to_owned(),
            size: 100,
        });
        assert_eq!(offers, Vec::from_iter(expected), "{version}");
    }
}

#[test]
fn a_yes_takes_the_new_version_and_the_old_one_stays_until_the_new_one_started() {
    let host = Host::new();
    let mut bench = Bench::new(&[host.address()], false, DAY);
    bench.updates.started().unwrap();
    host.put_list("sixstar.json", &newer(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));

    bench.updates.say_yes(Part::Larp).unwrap();
    let after_yes = (Some("v1.4.0"), "GE-Proton11-17", Some("v1.3.1"), None);
    assert_eq!(versions(&bench.updates.for_start()), after_yes);
    let [_larp, proton, launcher] = offers_of_newer().try_into().unwrap();
    assert_eq!(bench.updates.offers(), [proton.clone(), launcher.clone()]);

    bench.restart(&[gone()], false, DAY);
    assert_eq!(versions(&bench.updates.for_start()), after_yes);

    bench.updates.started().unwrap();
    let started = (Some("v1.4.0"), "GE-Proton11-17", None, None);
    assert_eq!(versions(&bench.updates.for_start()), started);
    bench.restart(&[gone()], false, DAY);
    assert_eq!(versions(&bench.updates.for_start()), started);
    assert_eq!(bench.updates.offers(), [proton, launcher.clone()]);

    bench.updates.say_yes(Part::Proton).unwrap();
    let both = (
        Some("v1.4.0"),
        "GE-Proton11-18",
        None,
        Some("GE-Proton11-17"),
    );
    assert_eq!(versions(&bench.updates.for_start()), both);
    assert_eq!(bench.updates.offers(), [launcher]);
}

/// A start of a build from its maker's release keeps the Proton it started with, and leaves
/// larp's new version beside the old one, since larp did not start; larp's own start takes it.
#[test]
fn a_start_of_another_build_keeps_its_proton_and_leaves_larps_new_version_beside_the_old() {
    let host = Host::new();
    let mut bench = Bench::new(&[host.address()], false, DAY);
    bench.updates.started().unwrap();
    host.put_list("sixstar.json", &newer(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    bench.updates.say_yes(Part::Larp).unwrap();
    bench.updates.say_yes(Part::Proton).unwrap();
    assert_eq!(
        versions(&bench.updates.for_start()),
        (
            Some("v1.4.0"),
            "GE-Proton11-18",
            Some("v1.3.1"),
            Some("GE-Proton11-17")
        )
    );

    bench.updates.started_build().unwrap();
    let after_build = (Some("v1.4.0"), "GE-Proton11-18", Some("v1.3.1"), None);
    assert_eq!(versions(&bench.updates.for_start()), after_build);
    bench.restart(&[gone()], false, DAY);
    assert_eq!(versions(&bench.updates.for_start()), after_build);

    bench.updates.started().unwrap();
    assert_eq!(
        versions(&bench.updates.for_start()),
        (Some("v1.4.0"), "GE-Proton11-18", None, None)
    );
}

/// A kept list naming GE-Proton11-17 and a newer one naming GE-Proton11-19: the start keeps 11-17,
/// also after a restart, until the person takes the offer, which names both and the new size.
#[test]
fn a_kept_proton_stays_until_the_offer_of_ge_proton_11_19_is_taken() {
    let host = Host::new();
    let mut bench = Bench::new(&[host.address()], false, DAY);
    bench.updates.started().unwrap();
    let mut newer = list(11);
    newer["proton"] = json!({
        "version": "GE-Proton11-19",
        "files": [file("GE-Proton11-19-x86_64.tar.gz", "tar.gz", 599_002_993)],
    });
    host.put_list("sixstar.json", &newer, &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));

    let offer = Offer::Proton {
        from: "GE-Proton11-17".to_owned(),
        to: "GE-Proton11-19".to_owned(),
        size: 599_002_993,
    };
    let kept = (Some("v1.3.1"), "GE-Proton11-17", None, None);
    assert_eq!(bench.updates.offers(), std::slice::from_ref(&offer));
    assert_eq!(versions(&bench.updates.for_start()), kept);
    bench.restart(&[gone()], false, DAY);
    assert_eq!(versions(&bench.updates.for_start()), kept);
    assert_eq!(bench.updates.offers(), [offer]);

    bench.updates.say_yes(Part::Proton).unwrap();
    let taken = (
        Some("v1.3.1"),
        "GE-Proton11-19",
        None,
        Some("GE-Proton11-17"),
    );
    assert_eq!(versions(&bench.updates.for_start()), taken);
    assert_eq!(bench.updates.offers(), []);
}

/// A record written before the built-in list named hosts still counts: its pin of the built-in
/// list has no hosts field, and the version the person started stays until they take the offer.
#[test]
fn a_record_written_before_the_built_in_list_named_hosts_stays_in_use() {
    let host = Host::new();
    let mut bench = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &newer(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));

    let old_built_in = list(10).to_string();
    let record = json!({
        "checked_at": null,
        "larp": {
            "in_use": { "list": old_built_in, "signature": "" },
            "trying": null,
        },
        "proton": {
            "in_use": { "list": old_built_in, "signature": "" },
            "trying": null,
        },
    });
    fs::write(bench.folder.path().join("updates.json"), record.to_string()).unwrap();
    bench.restart(&[host.address()], false, DAY);
    assert_eq!(
        versions(&bench.updates.for_start()),
        (Some("v1.3.1"), "GE-Proton11-17", None, None)
    );
    assert_eq!(bench.updates.offers(), offers_of_newer());
}

/// An unsigned pin cannot swap a built-in file's address for another: anything else than the
/// built-in list, or an earlier one naming the built-in's own files, is no pin at all.
#[test]
fn an_unsigned_record_with_another_file_address_is_not_used() {
    let host = Host::new();
    let mut bench = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &newer(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));

    let mut changed = list(10);
    changed["larp"][0]["file"]["addresses"] = json!(["https://elsewhere.example/larp.zip"]);
    let changed = changed.to_string();
    let record = json!({
        "checked_at": null,
        "larp": {
            "in_use": { "list": changed, "signature": "" },
            "trying": null,
        },
        "proton": {
            "in_use": { "list": changed, "signature": "" },
            "trying": null,
        },
    });
    fs::write(bench.folder.path().join("updates.json"), record.to_string()).unwrap();
    bench.restart(&[host.address()], false, DAY);
    assert_eq!(
        versions(&bench.updates.for_start()),
        (Some("v1.4.0"), "GE-Proton11-18", None, None)
    );
}

/// A record whose built-in list names fewer addresses of the same files still counts: a file
/// keeps the addresses it had when an official one is added.
#[test]
fn a_record_with_fewer_addresses_of_the_same_files_stays_in_use() {
    let folder = Scratch::new("fewer-addresses");
    let key = Key::new();
    let mut built_in = list(10);
    built_in["sdl3"]["files"][0]["addresses"] = json!([
        "https://one.example/sdl3.zip",
        "https://two.example/sdl3.zip",
    ]);
    let mut older = built_in.clone();
    older["sdl3"]["files"][0]["addresses"] = json!(["https://one.example/sdl3.zip"]);
    let mut lists = Lists::open_from(folder.path(), &key.public, &built_in.to_string()).unwrap();
    let newer_text = newer(11).to_string();
    assert_eq!(
        lists
            .accept(newer_text.as_bytes(), &key.sign(newer_text.as_bytes()))
            .unwrap(),
        Accepted::New
    );
    let old_built_in = older.to_string();
    let record = json!({
        "checked_at": null,
        "larp": {
            "in_use": { "list": old_built_in, "signature": "" },
            "trying": null,
        },
        "proton": {
            "in_use": { "list": old_built_in, "signature": "" },
            "trying": null,
        },
    });
    fs::write(folder.path().join("updates.json"), record.to_string()).unwrap();
    let (sender, _events) = mpsc::channel();
    let told = move |event| {
        if let Err(_gone) = sender.send(event) {}
    };
    let updates = Updates::start_with(
        lists,
        folder.path(),
        Some(CardMaker::Amd),
        false,
        false,
        (Vec::new(), pace(DAY), Conduct::RELEASED),
        told,
    )
    .unwrap();
    assert_eq!(
        versions(&updates.for_start()),
        (Some("v1.3.1"), "GE-Proton11-17", None, None)
    );
}

#[test]
fn before_the_first_start_the_list_in_use_counts() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &newer(11), &bench.key);
    bench.updates.check_now();
    let Checked::New(news) = bench.checked() else {
        panic!("a newer list");
    };
    let [_larp, _proton, launcher] = offers_of_newer().try_into().unwrap();
    assert_eq!(news.offers, [launcher]);
    let using = bench.updates.for_start();
    assert_eq!(
        versions(&using),
        (Some("v1.4.0"), "GE-Proton11-18", None, None)
    );
}

#[test]
fn a_version_kept_from_before_a_key_change_still_counts() {
    let host = Host::new();
    let mut bench = Bench::new(&[host.address()], false, DAY);
    let next = Key::new();
    let mut hands_over = newer(11);
    hands_over["next_key"] = next.public.clone().into();
    host.put_list("sixstar.json", &hands_over, &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    bench.updates.started().unwrap();

    let mut by_next = newer(12);
    by_next["larp"] = json!([larp("v1.5.0", "none", 1600)]);
    host.put_list("sixstar.json", &by_next, &next);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));

    bench.restart(&[gone()], false, DAY);
    assert_eq!(bench.serial(), 12);
    let using = bench.updates.for_start();
    assert_eq!(
        versions(&using),
        (Some("v1.4.0"), "GE-Proton11-18", None, None)
    );
}

#[test]
fn a_kept_version_whose_list_was_changed_is_not_used() {
    let host = Host::new();
    let mut bench = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &list(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    bench.updates.started().unwrap();
    host.put_list("sixstar.json", &newer(12), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));

    let record = bench.folder.path().join("updates.json");
    let text = fs::read_to_string(&record).unwrap();
    assert!(text.contains("v1.3.1"));
    fs::write(&record, text.replace("v1.3.1", "v9.9.9")).unwrap();
    bench.restart(&[gone()], false, DAY);
    let using = bench.updates.for_start();
    assert_eq!(
        versions(&using),
        (Some("v1.4.0"), "GE-Proton11-18", None, None)
    );

    let mut unsigned: Value = serde_json::from_str(&text).unwrap();
    unsigned["larp"]["in_use"]["signature"] = "".into();
    unsigned["proton"]["in_use"]["signature"] = "".into();
    fs::write(&record, unsigned.to_string()).unwrap();
    bench.restart(&[gone()], false, DAY);
    let using = bench.updates.for_start();
    assert_eq!(
        versions(&using),
        (Some("v1.4.0"), "GE-Proton11-18", None, None),
        "a list without signature that is not the built-in one"
    );

    fs::write(&record, text).unwrap();
    bench.restart(&[gone()], false, DAY);
    let using = bench.updates.for_start();
    assert_eq!(
        versions(&using),
        (Some("v1.3.1"), "GE-Proton11-17", None, None),
        "the control"
    );
}

// A read-only folder is made with Unix modes; Windows gives a folder no mode that stops writes.
#[cfg(unix)]
#[test]
fn a_yes_that_cannot_be_kept_changes_nothing() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    bench.updates.started().unwrap();
    host.put_list("sixstar.json", &newer(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));

    let folder = bench.folder.path();
    fs::set_permissions(folder, fs::Permissions::from_mode(0o500)).unwrap();
    let refused = bench.updates.say_yes(Part::Larp);
    let not_started = bench.updates.started();
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
    let error = refused.unwrap_err();
    assert_eq!(error.path, folder.join("updates.json"));
    assert_eq!(error.source.kind(), io::ErrorKind::PermissionDenied);
    assert!(not_started.is_err());
    let using = bench.updates.for_start();
    assert_eq!(
        versions(&using),
        (Some("v1.3.1"), "GE-Proton11-17", None, None)
    );
    assert_eq!(bench.updates.offers(), offers_of_newer());
}

/// The window and `--play` keep their versions in one folder: a start one of them keeps stays kept
/// after the other, which read the folder before, saves a check of its own, and the reverse.
#[test]
fn two_launchers_on_one_folder_keep_what_the_other_saved() {
    let host = Host::new();
    host.put_list("sixstar.json", &list(10), &Key::new());
    let window = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &list(10), &window.key);
    let record = || -> Value {
        serde_json::from_slice(&fs::read(window.folder.path().join("updates.json")).unwrap())
            .unwrap()
    };

    // `--play`, opened after the window, keeps its start.
    let (play, _events) = open(&window.folder, &window.key, &[gone()], false, DAY);
    play.started().unwrap();
    let start = record()["larp"]["in_use"].clone();
    assert!(!start.is_null());

    // The window saves the end of a check from what it read before: the start stays.
    window.updates.check_now();
    assert!(matches!(window.checked(), Checked::UpToDate { .. }));
    assert_eq!(
        record()["larp"]["in_use"],
        start,
        "the check erased the start"
    );
    let checked_at = record()["checked_at"].clone();
    assert!(!checked_at.is_null());

    // `--play` keeps another start: the window's check stays.
    play.started().unwrap();
    assert_eq!(
        record()["checked_at"],
        checked_at,
        "the start erased the check"
    );
    assert_eq!(record()["larp"]["in_use"], start);
}

/// Two windows read one folder at their start, and the person takes a newer larp in one of them. The
/// other starts and offers what that one left once it looks again, before and after its first start.
#[test]
fn a_launcher_that_looks_again_starts_and_offers_what_another_one_left() {
    let host = Host::new();
    let first = Bench::new(&[host.address()], false, DAY);
    first.updates.started().unwrap();
    let (waited, _events) = open(&first.folder, &first.key, &[gone()], false, DAY);
    host.put_list("sixstar.json", &newer(11), &first.key);
    first.updates.check_now();
    assert!(matches!(first.checked(), Checked::New(_)));
    first.updates.say_yes(Part::Larp).unwrap();

    waited.catch_up();
    let [_larp, proton, launcher] = offers_of_newer().try_into().unwrap();
    let rest = [proton, launcher];
    assert_eq!(
        versions(&waited.for_start()),
        (Some("v1.4.0"), "GE-Proton11-17", Some("v1.3.1"), None)
    );
    assert_eq!(waited.offers(), rest);

    first.updates.started().unwrap();
    waited.catch_up();
    assert_eq!(
        versions(&waited.for_start()),
        (Some("v1.4.0"), "GE-Proton11-17", None, None)
    );
    assert_eq!(waited.offers(), rest);
}

/// A host that lags behind gives a waiting window a list older than the one another window took: it
/// does not take that one's place, and nobody is offered the larp before.
#[test]
fn a_list_from_a_host_that_lags_does_not_replace_another_launchers_newer_one() {
    let (host, lagging) = (Host::new(), Host::new());
    let mut first = Bench::new(&[host.address()], false, DAY);
    first.updates.started().unwrap();
    let (waited, events) = open(&first.folder, &first.key, &[lagging.address()], false, DAY);
    host.put_list("sixstar.json", &newer(12), &first.key);
    first.updates.check_now();
    assert!(matches!(first.checked(), Checked::New(_)));
    first.updates.say_yes(Part::Larp).unwrap();

    let mut older = list(11);
    older["larp"] = json!([larp("v1.3.5", "partial", 1000)]);
    lagging.put_list("sixstar.json", &older, &first.key);
    waited.check_now();
    while !matches!(events.recv_timeout(PATIENCE).unwrap(), Event::Checked(_)) {}
    let [_larp, proton, launcher] = offers_of_newer().try_into().unwrap();
    let rest = [proton, launcher];
    assert_eq!(waited.with_lists(|lists| lists.current().serial), 12);
    assert_eq!(waited.offers(), rest);
    first.restart(&[gone()], false, DAY);
    assert_eq!(first.serial(), 12);
    assert_eq!(first.updates.offers(), rest);
}

/// The kept list is gone, so an older one is in use than the one the versions were taken from.
#[test]
fn a_list_older_than_the_version_in_use_offers_no_step_back() {
    let host = Host::new();
    let mut bench = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &newer(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    bench.updates.started().unwrap();
    fs::remove_file(bench.folder.path().join("list.json")).unwrap();
    bench.restart(&[gone()], false, DAY);
    assert_eq!(bench.serial(), 10);
    assert_eq!(
        versions(&bench.updates.for_start()),
        (Some("v1.4.0"), "GE-Proton11-18", None, None)
    );
    assert_eq!(bench.updates.offers(), []);
}

/// A version that could not be fetched was taken back on a full disk, say: a look at the folder,
/// which still names it, does not bring it back.
#[cfg(unix)]
#[test]
fn a_step_back_that_could_not_be_kept_outlives_a_look_at_the_folder() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    bench.updates.started().unwrap();
    host.put_list("sixstar.json", &newer(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    bench.updates.say_yes(Part::Larp).unwrap();

    let folder = bench.folder.path();
    fs::set_permissions(folder, fs::Permissions::from_mode(0o500)).unwrap();
    let not_kept = bench.updates.take_back();
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
    not_kept.unwrap_err();
    bench.updates.catch_up();
    assert_eq!(
        versions(&bench.updates.for_start()),
        (Some("v1.3.1"), "GE-Proton11-17", None, None)
    );
}

#[test]
fn a_card_of_another_maker_gets_the_larp_every_maker_shares() {
    let folder = Scratch::new("maker");
    let key = Key::new();
    let mut two_files = list(10);
    let mut nvidia = larp("v1.3.1", "partial", 1000);
    nvidia["maker"] = "nvidia".into();
    nvidia["file"]["addresses"] = json!(["https://one.example/larp-nvidia.zip"]);
    two_files["larp"] = json!([larp("v1.3.1", "partial", 1000), nvidia]);
    let larp_of = |built_in: &Value, maker| {
        let lists = Lists::open_from(folder.path(), &key.public, &built_in.to_string()).unwrap();
        let settings = (Vec::new(), pace(DAY), Conduct::RELEASED);
        let updates =
            Updates::start_with(lists, folder.path(), maker, false, false, settings, |_| {})
                .unwrap();
        let larp = updates.for_start().larp;
        larp.map(|larp| (larp.maker, larp.file.addresses))
    };
    let shared = Some((
        CardMaker::Amd,
        vec!["https://one.example/larp.zip".to_owned()],
    ));
    assert_eq!(larp_of(&list(10), None), shared);
    assert_eq!(larp_of(&list(10), Some(CardMaker::Intel)), shared);
    assert_eq!(larp_of(&two_files, Some(CardMaker::Amd)), shared);
    let own = Some((
        CardMaker::Nvidia,
        vec!["https://one.example/larp-nvidia.zip".to_owned()],
    ));
    assert_eq!(larp_of(&two_files, Some(CardMaker::Nvidia)), own);
    assert_eq!(larp_of(&two_files, None), None);
    assert_eq!(larp_of(&two_files, Some(CardMaker::Intel)), None);
}

#[test]
fn a_time_of_the_last_check_out_of_range_counts_as_none() {
    let host = Host::new();
    let mut bench = Bench::new(&[gone()], false, DAY);
    host.put_list("sixstar.json", &list(11), &bench.key);
    let record = json!({
        "checked_at": u64::MAX,
        "larp": { "in_use": null, "trying": null },
        "proton": { "in_use": null, "trying": null },
    });
    fs::write(bench.folder.path().join("updates.json"), record.to_string()).unwrap();
    bench.restart(&[host.address()], true, DAY);
    assert!(
        matches!(bench.checked(), Checked::New(_)),
        "the check is due"
    );
}

/// C3-m: a check under way that ends after the system check names the card offers the larp for
/// that card, not the one an unknown maker would get.
#[test]
fn a_check_under_way_uses_the_maker_the_system_check_learns() {
    let arrived = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let released = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let (host_arrived, host_released) = (Arc::clone(&arrived), Arc::clone(&released));
    let host = Host::answering(move |_, _| {
        {
            let (lock, cvar) = &*host_arrived;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        let (lock, cvar) = &*host_released;
        let mut open = lock.lock().unwrap();
        while !*open {
            open = cvar.wait(open).unwrap();
        }
        None
    });
    let bench = Bench::new(&[host.address()], false, DAY);
    bench.updates.started().unwrap();
    let mut by_maker = list(11);
    let mut nvidia = larp("v1.4.0", "full", 1000);
    nvidia["maker"] = "nvidia".into();
    by_maker["larp"] = json!([larp("v1.3.9", "partial", 1000), nvidia]);
    host.put_list("sixstar.json", &by_maker, &bench.key);

    bench.updates.check_now();
    {
        let (lock, cvar) = &*arrived;
        let mut came = lock.lock().unwrap();
        let deadline = Instant::now() + PATIENCE;
        while !*came {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "the host was never asked");
            let (guard, _) = cvar.wait_timeout(came, left).unwrap();
            came = guard;
        }
    }
    bench.updates.set_maker(Some(CardMaker::Nvidia));
    {
        let (lock, cvar) = &*released;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }
    let Checked::New(news) = bench.checked() else {
        panic!("the newer list is news");
    };
    assert_eq!(
        news.offers,
        vec![Offer::Larp {
            from: "v1.3.1".to_owned(),
            to: "v1.4.0".to_owned(),
            shaders_compile_again: Recompile::Full,
            test_build: false,
            size: 1000,
        }]
    );
    assert_eq!(bench.serial(), 11);
}

/// A newer list from a host changes the builds and mods on offer, and where a build's releases
/// come from, with no new launcher.
#[test]
fn a_newer_list_changes_the_builds_and_mods_on_offer() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    let offer = || {
        bench.updates.with_lists(|lists| {
            let current = lists.current();
            let builds: Vec<(String, String)> = current
                .builds
                .iter()
                .map(|build| (build.id.clone(), build.repository.clone()))
                .collect();
            let mods: Vec<String> = current.mods.iter().map(|entry| entry.id.clone()).collect();
            (builds, mods)
        })
    };
    assert_eq!(offer(), (vec![], vec![]));
    let build = |repository: &str| {
        json!({
            "id": "fast",
            "name": "Fast build",
            "line": "A larp fork made for speed.",
            "repository": repository,
            "executable": "bin/fast.exe",
            "systems": ["linux", "windows"],
            "not_makers": ["amd"],
        })
    };
    let mut zip = file("trainer.zip", "zip", 9);
    zip["installed"] = json!(["trainer.asi"]);
    let mut offering = list(11);
    offering["builds"] = json!([build("https://forge.example/maker/fast")]);
    offering["mods"] = json!([{
        "id": "trainer",
        "name": "Trainer",
        "line": "Spawns cars and changes the weather.",
        "licence": "GPL-3.0-or-later",
        "credits": "Made by the trainer's makers.",
        "files": [zip],
    }]);
    host.put_list("sixstar.json", &offering, &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    let text = str::to_owned;
    let first = vec![(text("fast"), text("https://forge.example/maker/fast"))];
    assert_eq!(offer(), (first, vec![text("trainer")]));

    let mut moved = list(12);
    moved["builds"] = json!([build("https://mirror.example/maker/fast")]);
    host.put_list("sixstar.json", &moved, &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    let second = vec![(text("fast"), text("https://mirror.example/maker/fast"))];
    assert_eq!(offer(), (second, vec![]));
}
