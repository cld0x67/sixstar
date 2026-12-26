//! When the hosts are asked, what goes out, and what their answers become.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Mutex};
use std::thread;

use super::*;
use crate::engine::list::is_host_base;
use crate::engine::state::Settings;

const DAY: Duration = Duration::from_hours(24);

/// The four list hosts the program falls back to when no list named one.
const FOUR_HOSTS: [&str; 4] = [
    "https://raw.githubusercontent.com/cld0x67/sixstar/list/",
    "https://git.gtahub.st/cloudy/sixstar/raw/branch/list/",
    "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
    "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=",
];

#[test]
fn every_host_gone_leaves_the_list_in_use_and_says_so() {
    let empty = Host::new();
    let hosts = [gone(), empty.address()];
    let bench = Bench::new(&hosts, true, DAY);
    let Checked::NoAnswer {
        daily,
        hosts: unanswered,
    } = bench.checked()
    else {
        panic!("expected no answer");
    };
    assert!(daily);
    let asked: Vec<_> = unanswered.into_iter().map(|host| host.host).collect();
    assert_eq!(asked, hosts);
    assert_eq!(bench.serial(), 10);
    assert!(!bench.folder.path().join("list.json").exists());

    bench.updates.set_daily(false);
    bench.updates.check_now();
    assert!(matches!(
        bench.checked(),
        Checked::NoAnswer { daily: false, .. }
    ));
}

#[test]
fn a_slow_host_delays_no_call_and_the_next_host_is_asked() {
    let slow = Host::answering(|_, _| {
        thread::sleep(Duration::from_secs(20));
        Some(Ok(()))
    });
    let good = Host::new();
    let mut bench = Bench::new(&[slow.address(), good.address()], false, DAY);
    good.put_list("sixstar.json", &list(11), &bench.key);

    bench.updates.check_now();
    let deadline = Instant::now() + PATIENCE;
    while slow.paths().is_empty() {
        assert!(Instant::now() < deadline, "the slow host was never asked");
        thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    assert_eq!(bench.serial(), 10);
    assert_eq!(bench.updates.for_start().proton.version, "GE-Proton11-17");
    assert_eq!(bench.updates.offers(), Vec::new());
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "{:?}",
        started.elapsed()
    );

    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
    assert_eq!(slow.paths(), ["/sixstar.json"]);
    assert_eq!(good.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);

    bench.restart(&[gone()], false, DAY);
    assert_eq!(bench.serial(), 11, "the list is kept for the next start");
}

#[test]
fn rubbish_from_every_host_is_refused_and_changes_nothing() {
    let (rubbish, empty) = (Host::new(), Host::new());
    rubbish.put("sixstar.json", b"<html>Not here</html>");
    rubbish.put("sixstar.json.minisig", b"<html>Not here</html>");
    empty.put("sixstar.json", b"");
    empty.put("sixstar.json.minisig", b"");
    let bench = Bench::new(&[rubbish.address(), empty.address()], false, DAY);

    bench.updates.check_now();
    let Checked::Refused(refusals) = bench.checked() else {
        panic!("expected refusals");
    };
    let reasons: Vec<_> = refusals
        .iter()
        .map(|refusal| (refusal.host.clone(), refusal.why.to_string()))
        .collect();
    assert_eq!(
        reasons,
        [
            (
                rubbish.address(),
                "the signature of the list cannot be read".to_owned()
            ),
            (empty.address(), "the list has no signature".to_owned()),
        ]
    );
    assert_eq!(bench.serial(), 10);
}

#[test]
fn an_unchanged_first_host_still_asks_the_next_and_a_newer_list_stops_the_round() {
    let (first, second, third) = (Host::new(), Host::new(), Host::new());
    let bench = Bench::new(
        &[first.address(), second.address(), third.address()],
        false,
        DAY,
    );
    first.put_list("sixstar.json", &list(11), &bench.key);
    second.put_list("sixstar.json", &list(12), &bench.key);
    third.put_list("sixstar.json", &list(13), &bench.key);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
    assert_eq!(second.paths(), NO_PATHS);
    assert_eq!(third.paths(), NO_PATHS);

    bench.updates.check_now();
    assert!(
        matches!(bench.checked(), Checked::New(_)),
        "an unchanged first host stopped the round"
    );
    assert_eq!(bench.serial(), 12, "the second host's list");
    assert_eq!(
        first.paths(),
        [
            "/sixstar.json",
            "/sixstar.json.minisig",
            "/sixstar.json",
            "/sixstar.json.minisig"
        ]
    );
    assert_eq!(second.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);
    assert_eq!(
        third.paths(),
        NO_PATHS,
        "the accepting host ended the round"
    );
}

#[test]
fn an_older_first_host_does_not_stop_a_newer_list_on_the_next() {
    let (first, second) = (Host::new(), Host::new());
    let bench = Bench::new(&[first.address(), second.address()], false, DAY);
    second.put_list("sixstar.json", &list(12), &bench.key);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 12);

    first.put_list("sixstar.json", &list(11), &bench.key);
    second.put_list("sixstar.json", &list(13), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 13);
}

#[test]
fn a_same_serial_other_bytes_host_does_not_stop_a_newer_list() {
    let twin = Host::new();
    let newer = Host::new();
    let bench = Bench::new(&[twin.address(), newer.address()], false, DAY);
    let mut same_serial = list(10);
    same_serial["launcher"]["news"] = "Another sentence.".into();
    twin.put_list("sixstar.json", &same_serial, &bench.key);
    newer.put_list("sixstar.json", &list(11), &bench.key);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
    assert_eq!(twin.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);
    assert_eq!(newer.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);
}

#[test]
fn personal_hosts_are_asked_first_and_removed_without_a_restart() {
    let personal = Host::new();
    let official = Host::new();
    let bench = Bench::new(&[official.address()], false, DAY);
    personal.put_list("sixstar.json", &list(11), &bench.key);
    official.put_list("sixstar.json", &list(12), &bench.key);
    bench.updates.set_hosts(vec![personal.address()]);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
    assert_eq!(personal.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);
    assert_eq!(
        official.paths(),
        NO_PATHS,
        "the reaching personal host ended the round"
    );

    bench.updates.set_hosts(Vec::new());
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 12);
    assert_eq!(official.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);
}

#[test]
fn the_update_starter_keeps_the_persons_valid_hosts_in_order_and_daily_off() {
    let (personal, second, official) = (Host::new(), Host::new(), Host::new());
    let folder = Scratch::new("starter-hosts");
    let key = Key::new();
    let mut built_in = list(10);
    built_in["hosts"] = json!([official.address()]);
    let lists = Lists::open_from(folder.path(), &key.public, &built_in.to_string()).unwrap();
    let (sender, events) = std::sync::mpsc::channel();
    let told = move |event: Event| {
        if let Err(_gone) = sender.send(event) {}
    };
    let updates = Updates::start_with_hosts(
        lists,
        folder.path(),
        Some(CardMaker::Amd),
        false,
        vec![
            "https://user@bad.example/".to_owned(),
            personal.address(),
            "https://bad.example/list".to_owned(),
            "http://outside.example:8080/".to_owned(),
            "http://127.0.0.1.example:8080/".to_owned(),
            second.address(),
        ],
        told,
    )
    .unwrap();
    let started = updates.start_inputs();
    assert!(!started.daily);
    assert_eq!(
        started.hosts,
        [personal.address(), second.address(), official.address()]
    );

    personal.put_list("sixstar.json", &list(11), &key);
    updates.check_now();
    loop {
        match events.recv_timeout(PATIENCE) {
            Ok(Event::Checking) => {}
            Ok(Event::Checked(Checked::New(_))) => break,
            Ok(other) => panic!("unexpected event: {other:?}"),
            Err(error) => panic!("no check ended: {error}"),
        }
    }
    assert_eq!(updates.with_lists(|lists| lists.current().serial), 11);
    assert_eq!(personal.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);
    assert_eq!(second.paths(), NO_PATHS);
    assert_eq!(official.paths(), NO_PATHS);

    updates.set_hosts(Vec::new());
    assert_eq!(updates.start_inputs().hosts, [official.address()]);
}

#[test]
fn the_update_starter_asks_an_unchanged_first_host_then_a_newer_second() {
    let (first, second, official) = (Host::new(), Host::new(), Host::new());
    let folder = Scratch::new("starter-order");
    let key = Key::new();
    let mut built_in = list(10);
    built_in["hosts"] = json!([official.address()]);
    let built_in_text = built_in.to_string();
    let lists = Lists::open_from(folder.path(), &key.public, &built_in_text).unwrap();
    let (sender, events) = std::sync::mpsc::channel();
    let told = move |event: Event| {
        if let Err(_gone) = sender.send(event) {}
    };
    let updates = Updates::start_with_hosts(
        lists,
        folder.path(),
        Some(CardMaker::Amd),
        false,
        vec![
            "https://user@bad.example/".to_owned(),
            first.address(),
            "https://bad.example/list".to_owned(),
            second.address(),
        ],
        told,
    )
    .unwrap();
    let started = updates.start_inputs();
    assert!(!started.daily);
    assert_eq!(
        started.hosts,
        [first.address(), second.address(), official.address()]
    );

    first.put("sixstar.json", built_in_text.as_bytes());
    first.put("sixstar.json.minisig", &key.sign(built_in_text.as_bytes()));
    second.put_list("sixstar.json", &list(11), &key);
    updates.check_now();
    loop {
        match events.recv_timeout(PATIENCE) {
            Ok(Event::Checking) => {}
            Ok(Event::Checked(Checked::New(_))) => break,
            Ok(other) => panic!("unexpected event: {other:?}"),
            Err(error) => panic!("no check ended: {error}"),
        }
    }
    let pair = [
        "/sixstar.json".to_owned(),
        "/sixstar.json.minisig".to_owned(),
    ];
    assert_eq!(updates.with_lists(|lists| lists.current().serial), 11);
    assert_eq!(first.paths(), pair);
    assert_eq!(second.paths(), pair);
    assert_eq!(official.paths(), NO_PATHS);

    updates.set_hosts(Vec::new());
    assert_eq!(updates.start_inputs().hosts, [official.address()]);
    official.put_list("sixstar.json", &list(12), &key);
    updates.check_now();
    loop {
        match events.recv_timeout(PATIENCE) {
            Ok(Event::Checking) => {}
            Ok(Event::Checked(Checked::New(_))) => break,
            Ok(other) => panic!("unexpected event: {other:?}"),
            Err(error) => panic!("no check ended: {error}"),
        }
    }
    assert_eq!(updates.with_lists(|lists| lists.current().serial), 12);
    assert_eq!(first.paths(), pair);
    assert_eq!(second.paths(), pair);
    assert_eq!(official.paths(), pair);
}

#[test]
fn only_the_local_test_server_bases_use_http_in_the_library_test_build() {
    for good in [
        "http://127.0.0.1:1/",
        "http://127.0.0.1:8080/",
        "http://127.0.0.1:65535/",
        "http://127.0.0.1:8080/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
        "http://127.0.0.1:8080/project/uwuclxdy/sixstar-list/blob/raw?file=",
        "https://one.example/",
        "https://one.example/list/",
        "https://raw.githubusercontent.com/cld0x67/sixstar/list/",
        "https://git.gtahub.st/cloudy/sixstar/raw/branch/list/",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=",
    ] {
        assert!(is_host_base(good), "{good}");
    }
    for bad in [
        "http://one.example/",
        "http://one.example/list/",
        "http://10.0.0.1:8080/",
        "http://192.168.0.1:8080/",
        "http://127.0.0.2:8080/",
        "http://localhost:8080/",
        "http://[::1]:8080/",
        "http://127.0.0.1:0/",
        "http://127.0.0.1:00/",
        "http://127.0.0.1:08080/",
        "http://127.0.0.1:+8080/",
        "http://127.0.0.1:/",
        "http://127.0.0.1: 8080/",
        "http://127.0.0.1:65536/",
        "http://127.0.0.1:99999/",
        "http://127.0.0.1:8080x/",
        "http://127.0.0.1:8080/list/",
        "http://127.0.0.1:8080/list",
        "http://127.0.0.1:8080//",
        "http://127.0.0.1:8080/?q=/",
        "http://127.0.0.1:8080/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&path=&ref=list",
        "http://127.0.0.1:8080/project/uwuclxdy/sixstar-list/blob/raw?files=",
        "http://127.0.0.1:8080",
        "http://127.0.0.1.example:8080/",
        "http://127.0.0.1.:8080/",
        "http://127.0.0.10:8080/",
        "http://x127.0.0.1:8080/",
        "http://user@127.0.0.1:8080/",
        "https://127.0.0.1:8080/",
        "HTTP://127.0.0.1:8080/",
        "http://127.0.0.1:8080/\n",
    ] {
        assert!(!is_host_base(bad), "{bad:?}");
    }
}

#[test]
fn a_bad_personal_host_is_skipped_and_the_official_host_answers() {
    let personal = Host::new();
    let official = Host::new();
    let bench = Bench::new(&[official.address()], false, DAY);
    personal.put_list("sixstar.json", &list(11), &Key::new());
    official.put_list("sixstar.json", &list(12), &bench.key);
    bench.updates.set_hosts(vec![
        personal.address(),
        "https://user@bad.example/".to_owned(),
    ]);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 12);
    let personal_paths = personal.paths();
    assert!(personal_paths.contains(&"/sixstar.json".to_owned()));
    assert!(personal_paths.contains(&"/sixstar.json.minisig".to_owned()));
    assert_eq!(official.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);
}

#[test]
fn an_accepted_lists_hosts_are_asked_from_the_next_check_on() {
    let first = Host::new();
    let next = Host::new();
    let bench = Bench::new(&[first.address()], false, DAY);
    let mut newer = list(11);
    newer["hosts"] = json!([next.address()]);
    first.put_list("sixstar.json", &newer, &bench.key);
    next.put_list("sixstar.json", &list(12), &bench.key);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
    assert_eq!(
        next.paths(),
        NO_PATHS,
        "a new host list applies to the next check"
    );
    assert_eq!(first.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 12);
    assert_eq!(
        first.paths(),
        ["/sixstar.json", "/sixstar.json.minisig"],
        "the replaced host is asked no more"
    );
    assert_eq!(next.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
    assert_eq!(first.paths().len(), 2);
    assert_eq!(next.paths().len(), 4);
}

#[test]
fn hostless_successors_keep_the_last_signed_hosts_across_restarts() {
    for handover in [None, Some(11), Some(12)] {
        let (first, next, replacement) = (Host::new(), Host::new(), Host::new());
        let built_in = [first.address()];
        let mut bench = Bench::new(&built_in, false, DAY);
        let second = Key::new();
        let mut named = list(11);
        named["hosts"] = json!([next.address()]);
        let mut plain = list(12);
        if handover == Some(11) {
            named["next_key"] = json!(second.public);
        } else if handover == Some(12) {
            plain["next_key"] = json!(second.public);
        }
        first.put_list("sixstar.json", &named, &bench.key);
        bench.updates.check_now();
        assert!(matches!(bench.checked(), Checked::New(_)));
        assert_eq!(bench.serial(), 11);
        assert_eq!(next.paths(), NO_PATHS);
        next.put_list(
            "sixstar.json",
            &plain,
            if handover == Some(11) {
                &second
            } else {
                &bench.key
            },
        );
        bench.updates.check_now();
        assert!(matches!(bench.checked(), Checked::New(_)));
        assert_eq!(bench.serial(), 12);
        let pair = ["/sixstar.json", "/sixstar.json.minisig"];
        assert_eq!(next.paths(), pair);
        for serial in [13, 14] {
            bench.restart(&built_in, false, DAY);
            assert_eq!(bench.serial(), serial - 1);
            let mut newer = list(serial);
            if serial == 14 {
                newer["hosts"] = json!([replacement.address()]);
            }
            let signer = if handover.is_some() {
                &second
            } else {
                &bench.key
            };
            next.put_list("sixstar.json", &newer, signer);
            bench.updates.check_now();
            assert!(matches!(bench.checked(), Checked::New(_)), "{handover:?}");
            assert_eq!(bench.serial(), serial);
            assert_eq!(replacement.paths(), NO_PATHS);
        }
        assert_eq!(next.paths(), pair.repeat(3));
        bench.restart(&built_in, false, DAY);
        assert_eq!(bench.serial(), 14);
        bench.updates.check_now();
        assert!(matches!(bench.checked(), Checked::NoAnswer { .. }));
        assert_eq!(first.paths(), pair);
        assert_eq!(next.paths(), pair.repeat(3));
        assert_eq!(replacement.paths(), ["/sixstar.json"]);
    }
}

#[test]
fn an_invalid_host_proof_does_not_replace_the_current_list_or_choose_a_host() {
    let (first, other) = (Host::new(), Host::new());
    let built_in = [first.address()];
    let mut bench = Bench::new(&built_in, false, DAY);
    let path = bench.folder.path().join("list.json");
    first.put_list("sixstar.json", &list(15), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    let saved: Vec<Value> = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let proof = |serial| {
        let mut named = list(serial);
        named["hosts"] = json!([other.address()]);
        let text = named.to_string();
        let signature = String::from_utf8(bench.key.sign(text.as_bytes())).unwrap();
        json!({ "list": text, "signature": signature })
    };
    let mut unsigned = proof(13);
    unsigned["signature"] = json!("");
    let mut edited = proof(13);
    edited["list"] = proof(14)["list"].clone();
    let cases = [
        vec![unsigned],
        vec![edited],
        vec![proof(9)],
        vec![proof(10)],
        vec![proof(15)],
        vec![proof(16)],
        vec![proof(14), proof(13)],
        vec![proof(13), proof(14)],
    ];
    for mut records in cases {
        records.extend_from_slice(&saved);
        fs::write(&path, serde_json::to_vec(&records).unwrap()).unwrap();
        bench.restart(&built_in, false, DAY);
        assert_eq!(bench.serial(), 15);
        bench.updates.check_now();
        assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
        assert_eq!(other.paths(), NO_PATHS);
    }
    assert_eq!(
        first.paths(),
        ["/sixstar.json", "/sixstar.json.minisig"].repeat(9)
    );
}

#[test]
fn a_newer_format_list_is_not_hidden_by_an_older_host() {
    let new_format = Host::new();
    let older = Host::new();
    let bench = Bench::new(&[new_format.address(), older.address()], false, DAY);
    let mut future = list(11);
    future["format"] = json!(2);
    new_format.put_list("sixstar.json", &future, &bench.key);
    older.put_list("sixstar.json", &list(9), &bench.key);

    bench.updates.check_now();
    let Checked::Refused(refusals) = bench.checked() else {
        panic!("expected the newer format refusal");
    };
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(refusals[0].host, new_format.address());
    assert!(
        matches!(&refusals[0].why, Refused::NewerFormat { format: 2 }),
        "{:?}",
        refusals[0].why
    );
    assert_eq!(bench.serial(), 10);
}

#[test]
fn a_list_that_cannot_be_kept_is_not_hidden_by_an_older_host() {
    let newer = Host::new();
    let older = Host::new();
    let bench = Bench::new(&[newer.address(), older.address()], false, DAY);
    newer.put_list("sixstar.json", &list(11), &bench.key);
    older.put_list("sixstar.json", &list(9), &bench.key);
    fs::create_dir_all(bench.folder.path().join("list.json.tmp")).unwrap();

    bench.updates.check_now();
    let Checked::Refused(refusals) = bench.checked() else {
        panic!("expected the refused save");
    };
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(refusals[0].host, newer.address());
    assert!(
        matches!(&refusals[0].why, Refused::NotKept { .. }),
        "{:?}",
        refusals[0].why
    );
    assert_eq!(bench.serial(), 10);
}

#[test]
fn a_host_that_sends_no_signature_leaves_every_host_unanswered() {
    let host = Host::new();
    host.put("sixstar.json", list(11).to_string().as_bytes());
    let bench = Bench::new(&[host.address()], false, DAY);

    bench.updates.check_now();
    let Checked::NoAnswer { hosts, .. } = bench.checked() else {
        panic!("expected no answer");
    };
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    assert_eq!(hosts[0].host, host.address());
    assert!(hosts[0].detail.contains("404"), "{:?}", hosts[0].detail);
    assert_eq!(bench.serial(), 10);
}

#[test]
fn a_host_that_lags_behind_leaves_the_person_up_to_date() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &list(12), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));

    host.put_list("sixstar.json", &list(11), &bench.key);
    bench.updates.check_now();
    let before = SystemTime::now();
    let Checked::UpToDate { at } = bench.checked() else {
        panic!("an older list is no news");
    };
    assert!(at <= SystemTime::now() && at + Duration::from_secs(5) >= before);

    let mut twin = list(12);
    twin["launcher"]["news"] = "Another sentence.".into();
    host.put_list("sixstar.json", &twin, &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
    assert_eq!(bench.serial(), 12);
}

#[test]
fn a_request_is_the_plain_request_and_nothing_else() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &list(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));

    let door = host.server.door;
    let plain = |file: &str| format!("GET /{file} HTTP/1.1\naccept: */*\nhost: {door}");
    let sent: Vec<_> = host.server.requests().into_iter().map(|r| r.all).collect();
    let list = plain("sixstar.json");
    let signature = plain("sixstar.json.minisig");
    assert_eq!(sent, [list.clone(), signature.clone(), list, signature]);
}

#[test]
fn the_daily_check_asks_once_a_day_and_never_when_it_is_off() {
    let host = Host::new();
    let day = Duration::from_secs(2);
    let mut bench = Bench::new(&[host.address()], true, day);
    host.put_list("sixstar.json", &list(11), &bench.key);

    let first = bench.events_within(day / 2);
    assert_eq!(checks(&first), 1, "{first:?}");
    let next = bench.events_within(day * 3);
    assert!((1..=3).contains(&checks(&next)), "{next:?}");

    bench.restart(&[host.address()], true, day * 1000);
    let asked = host.paths().len();
    let after_restart = bench.events_within(day);
    assert_eq!(checks(&after_restart), 0, "the last check is remembered");

    bench.restart(&[host.address()], false, Duration::from_millis(100));
    let off = bench.events_within(day);
    assert_eq!(checks(&off), 0, "{off:?}");
    assert_eq!(host.paths().len(), asked);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
}

#[test]
fn nothing_is_asked_while_a_game_runs() {
    let host = Host::new();
    let day = Duration::from_millis(300);
    let bench = Bench::new(&[host.address()], false, day);
    host.put_list("sixstar.json", &list(11), &bench.key);
    bench.updates.game_started();
    bench.updates.set_daily(true);

    bench.updates.check_now();
    let during = bench.events_within(day * 5);
    assert!(
        matches!(during.as_slice(), [Event::Checked(Checked::AfterTheGame)]),
        "{during:?}"
    );
    assert_eq!(host.paths(), NO_PATHS);
    assert_eq!(bench.serial(), 10);

    bench.updates.game_ended();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
}

#[test]
fn a_game_that_starts_ends_the_check_and_it_runs_again_after_the_game() {
    let slow = Host::answering(|request, _| {
        (request.path == "/sixstar.json").then(|| {
            thread::sleep(Duration::from_secs(20));
            Ok(())
        })
    });
    let good = Host::new();
    let bench = Bench::new(&[slow.address(), good.address()], false, DAY);
    good.put_list("sixstar.json", &list(11), &bench.key);

    bench.updates.check_now();
    let deadline = Instant::now() + PATIENCE;
    while slow.paths().is_empty() {
        assert!(Instant::now() < deadline, "the slow host was never asked");
        thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    bench.updates.game_started();
    assert!(matches!(bench.checked(), Checked::AfterTheGame));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    let quiet = bench.events_within(Duration::from_secs(3));
    assert!(quiet.is_empty(), "{quiet:?}");
    assert_eq!(good.paths(), NO_PATHS);
    assert_eq!(bench.serial(), 10);
    assert_eq!(bench.updates.checked_at(), None);

    bench.updates.game_ended();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
}

#[test]
fn a_list_signed_by_a_new_key_counts_after_each_handover() {
    let host = Host::new();
    let mut bench = Bench::new(&[host.address()], false, DAY);
    let (second, third) = (Key::new(), Key::new());
    let mut hands_to_second = list(11);
    hands_to_second["next_key"] = second.public.clone().into();
    let mut hands_to_third = list(12);
    hands_to_third["next_key"] = third.public.clone().into();
    let first_handover = format!("sixstar-key-{}.json", bench.key.number);
    let second_handover = format!("sixstar-key-{}.json", second.number);
    host.put_list(&first_handover, &hands_to_second, &bench.key);
    host.put_list(&second_handover, &hands_to_third, &second);
    host.put_list("sixstar.json", &list(13), &third);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 13);
    let trusted = bench
        .updates
        .with_lists(|lists| lists.trusted_key().to_owned());
    assert_eq!(trusted, third.public);
    let list = "/sixstar.json".to_owned();
    let signature = "/sixstar.json.minisig".to_owned();
    assert_eq!(
        host.paths(),
        [
            list,
            signature,
            format!("/{first_handover}"),
            format!("/{first_handover}.minisig"),
            format!("/{second_handover}"),
            format!("/{second_handover}.minisig"),
        ]
    );

    bench.restart(&[gone()], false, DAY);
    assert_eq!(bench.serial(), 13);
}

#[test]
fn a_host_that_hands_over_to_the_same_key_again_and_again_is_left_after_eight_tries() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    let mut to_itself = list(11);
    to_itself["next_key"] = bench.key.public.clone().into();
    let handover = format!("sixstar-key-{}.json", bench.key.number);
    host.put_list(&handover, &to_itself, &bench.key);
    host.put_list("sixstar.json", &list(12), &Key::new());

    let mut expected = vec![
        "/sixstar.json".to_owned(),
        "/sixstar.json.minisig".to_owned(),
    ];
    for _ in 0..8 {
        expected.push(format!("/{handover}"));
        expected.push(format!("/{handover}.minisig"));
    }
    bench.updates.check_now();
    assert!(
        matches!(bench.checked(), Checked::New(_)),
        "the handover itself is a list that counts"
    );
    assert_eq!(bench.serial(), 11);
    assert_eq!(host.paths(), expected);

    bench.updates.check_now();
    let Checked::Refused(refusals) = bench.checked() else {
        panic!("a list of another key");
    };
    let reasons: Vec<_> = refusals.iter().map(|r| r.why.to_string()).collect();
    assert_eq!(
        reasons,
        ["the list is signed with a key this launcher does not trust"]
    );
    assert_eq!(host.paths(), [expected.clone(), expected].concat());
}

#[test]
fn a_redirect_is_never_followed() {
    for shape in [
        "",
        "xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
        "project/uwuclxdy/sixstar-list/blob/raw?file=",
    ] {
        let good = Host::new();
        let target = format!("{}{shape}sixstar.json", good.address());
        let moved = Host::answering(move |_, stream| {
            let location = format!("Location: {target}\r\nContent-Length: 0\r\n");
            Some(head(stream, "302 Found", &location))
        });
        let base = format!("{}{shape}", moved.address());
        let bench = Bench::new(std::slice::from_ref(&base), false, DAY);
        good.put_list(&format!("{shape}sixstar.json"), &list(11), &bench.key);

        bench.updates.check_now();
        let Checked::NoAnswer { hosts, .. } = bench.checked() else {
            panic!("a host that only points elsewhere sent no list");
        };
        let expected = Unanswered {
            host: base.clone(),
            detail: format!("{base}sixstar.json answered 302"),
        };
        assert_eq!(hosts, [expected], "{base}");
        assert_eq!(good.paths(), NO_PATHS, "{base}");
    }
}

#[test]
fn a_clock_that_went_back_makes_the_check_due() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &list(11), &bench.key);
    bench.updates.set_daily(false);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    let last = bench.updates.checked_at().unwrap();
    let hour = Duration::from_hours(1);

    let shared = &bench.updates.shared;
    shared.lock().daily = true;
    assert_eq!(
        shared.until_due(last + hour),
        Some(Duration::from_hours(23))
    );
    assert_eq!(shared.until_due(last + DAY + hour), Some(Duration::ZERO));
    assert_eq!(shared.until_due(last - hour), Some(Duration::ZERO));
    assert_eq!(
        shared.until_due(last - Duration::from_hours(24 * 365 * 5)),
        Some(Duration::ZERO)
    );
    shared.lock().daily = false;
    assert_eq!(shared.until_due(last - hour), None);
}

#[test]
fn a_foreign_list_without_a_handover_is_refused() {
    let host = Host::new();
    let bench = Bench::new(&[host.address()], false, DAY);
    host.put_list("sixstar.json", &list(11), &Key::new());
    bench.updates.check_now();
    let Checked::Refused(refusals) = bench.checked() else {
        panic!("a list of another key");
    };
    let reasons: Vec<_> = refusals.iter().map(|r| r.why.to_string()).collect();
    assert_eq!(
        reasons,
        ["the list is signed with a key this launcher does not trust"]
    );
    assert_eq!(bench.serial(), 10);
}

#[test]
fn the_handover_file_is_named_by_the_key_number_minisign_shows() {
    let real = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
    assert_eq!(
        ask::handover_file(real).as_deref(),
        Some("sixstar-key-299152D06432C099.json")
    );
    for _ in 0..3 {
        let key = Key::new();
        let expected = format!("sixstar-key-{}.json", key.number);
        assert_eq!(ask::handover_file(&key.public), Some(expected));
    }
    assert_eq!(ask::handover_file("RWS*"), None);
    assert_eq!(ask::handover_file("RWSZ"), None);
}

#[test]
fn a_cancelled_handover_check_keeps_its_snapshot_and_the_next_check_asks_the_new_hosts() {
    let (arrived, arrival) = std::sync::mpsc::channel::<()>();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let (left, paused) = std::sync::mpsc::channel::<Result<(), String>>();
    let release_gate = Arc::new(Mutex::new(released));
    let closed = Arc::new(AtomicBool::new(false));
    let second = Key::new();
    let second_handover = format!("sixstar-key-{}.json", second.number);
    let second_handover_path = format!("/{second_handover}");
    let first_closed = Arc::clone(&closed);
    let first_release_gate = Arc::clone(&release_gate);
    let first_watched = second_handover_path.clone();
    let first = Host::answering(move |request, stream| {
        if first_closed.load(Ordering::SeqCst) {
            return Some(head(stream, "404 Not Found", "Content-Length: 0\r\n"));
        }
        if request.path == first_watched {
            if arrived.send(()).is_err() {
                return Some(head(stream, "404 Not Found", "Content-Length: 0\r\n"));
            }
            let gate = first_release_gate.lock();
            let result: Result<(), String> = match gate {
                Ok(gate) => match gate.recv_timeout(PATIENCE) {
                    Ok(()) => Ok(()),
                    Err(error) => Err(format!("the release did not arrive: {error}")),
                },
                Err(_poisoned) => Err("the release lock was poisoned".to_owned()),
            };
            let _sent = left.send(result);
            return Some(head(stream, "404 Not Found", "Content-Length: 0\r\n"));
        }
        None
    });
    let next = Host::new();
    let bench = Bench::new_with_answer(&[first.address()], false, DAY, PATIENCE);
    let third = Key::new();
    let first_handover = format!("sixstar-key-{}.json", bench.key.number);
    let mut handover = list(11);
    handover["next_key"] = json!(second.public);
    handover["hosts"] = json!([next.address()]);
    first.put_list(&first_handover, &handover, &bench.key);
    let mut second_handover_list = list(12);
    second_handover_list["next_key"] = json!(third.public);
    first.put_list(&second_handover, &second_handover_list, &second);
    first.put_list("sixstar.json", &list(13), &third);
    next.put_list("sixstar.json", &list(14), &second);

    bench.updates.check_now();
    assert!(
        arrival.recv_timeout(PATIENCE).is_ok(),
        "the handover request never reached the host"
    );
    let in_flight = vec![
        "/sixstar.json".to_owned(),
        "/sixstar.json.minisig".to_owned(),
        format!("/{first_handover}"),
        format!("/{first_handover}.minisig"),
        second_handover_path,
    ];
    assert_eq!(first.paths(), in_flight);
    assert_eq!(
        next.paths(),
        NO_PATHS,
        "the in-flight check keeps its original snapshot"
    );

    bench.updates.game_started();
    assert!(matches!(bench.checked(), Checked::AfterTheGame));
    match paused.try_recv() {
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => {
            panic!("the paused answer was dropped before its release")
        }
        Ok(result) => panic!("the host left the pause before its release: {result:?}"),
    }
    release
        .send(())
        .expect("signal the paused answer to finish");
    match paused.recv_timeout(PATIENCE) {
        Ok(Ok(())) => {}
        Ok(Err(reason)) => panic!("the paused answer failed: {reason}"),
        Err(error) => panic!("the host did not leave the pause: {error}"),
    }
    assert_eq!(next.paths(), NO_PATHS);

    closed.store(true, Ordering::SeqCst);
    bench.updates.game_ended();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 14);
    let pair = ["/sixstar.json", "/sixstar.json.minisig"];
    assert_eq!(next.paths(), pair);
    assert_eq!(first.paths(), in_flight);

    next.put_list("sixstar.json", &list(15), &second);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 15);
    assert_eq!(next.paths(), pair.repeat(2));
    assert_eq!(first.paths(), in_flight);
}

#[test]
fn an_uninterrupted_handover_keeps_its_hosts_and_the_next_check_uses_the_new_ones() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let host = |index: usize| {
        let order = Arc::clone(&order);
        Host::answering(move |_, _| {
            order.lock().unwrap().push(index);
            None
        })
    };
    let (first, old, named, later) = (host(0), host(1), host(2), host(3));
    let bench = Bench::new(&[first.address(), old.address()], false, DAY);
    let second = Key::new();
    let third = Key::new();
    let first_handover = format!("sixstar-key-{}.json", bench.key.number);
    let second_handover = format!("sixstar-key-{}.json", second.number);
    let pair = ["/sixstar.json", "/sixstar.json.minisig"];
    let mut handover = list(11);
    handover["next_key"] = json!(second.public);
    handover["hosts"] = json!([named.address(), later.address()]);
    first.put_list(&first_handover, &handover, &bench.key);
    first.put_list("sixstar.json", &list(13), &third);
    old.put_list("sixstar.json", &list(10), &second);
    named.put_list("sixstar.json", &list(14), &second);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
    assert_eq!(
        bench.updates.with_lists(|lists| lists.hosts().to_vec()),
        [named.address(), later.address()]
    );
    let first_paths = [
        "/sixstar.json".to_owned(),
        "/sixstar.json.minisig".to_owned(),
        format!("/{first_handover}"),
        format!("/{first_handover}.minisig"),
        format!("/{second_handover}"),
    ];
    assert_eq!(first.paths(), first_paths);
    assert_eq!(
        old.paths(),
        pair,
        "the check still asks the original second host after the handover"
    );
    assert_eq!(
        named.paths(),
        NO_PATHS,
        "the accepted list's hosts wait for the next check"
    );
    assert_eq!(later.paths(), NO_PATHS);
    assert_eq!(*order.lock().unwrap(), [0, 0, 0, 0, 0, 1, 1]);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 14);
    assert_eq!(named.paths(), pair);
    assert_eq!(later.paths(), NO_PATHS);
    assert_eq!(first.paths(), first_paths);
    assert_eq!(old.paths(), pair);
    assert_eq!(*order.lock().unwrap(), [0, 0, 0, 0, 0, 1, 1, 2, 2]);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
    assert_eq!(bench.serial(), 14);
    assert_eq!(named.paths(), pair.repeat(2));
    assert_eq!(later.paths(), ["/sixstar.json"]);
    assert_eq!(first.paths(), first_paths);
    assert_eq!(old.paths(), pair);
    assert_eq!(*order.lock().unwrap(), [0, 0, 0, 0, 0, 1, 1, 2, 2, 2, 2, 3]);
}

#[test]
fn a_refused_or_unwritable_successor_keeps_the_kept_bytes_and_the_next_checks_hosts() {
    let (first, next, other) = (Host::new(), Host::new(), Host::new());
    let bench = Bench::new(&[first.address()], false, DAY);
    let pair = ["/sixstar.json", "/sixstar.json.minisig"];
    let mut named = list(11);
    named["hosts"] = json!([next.address()]);
    first.put_list("sixstar.json", &named, &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
    assert_eq!(first.paths(), pair);
    assert_eq!(next.paths(), NO_PATHS);
    assert_eq!(other.paths(), NO_PATHS);
    let kept = bench.folder.path().join("list.json");
    let kept_before = fs::read(&kept).unwrap();

    let signed = list(12).to_string().into_bytes();
    let mut changed = list(12);
    changed["launcher"]["news"] = "Changed after signing.".into();
    next.put("sixstar.json.minisig", &bench.key.sign(&signed));
    next.put("sixstar.json", changed.to_string().as_bytes());
    bench.updates.check_now();
    let Checked::Refused(refusals) = bench.checked() else {
        panic!("an edited successor must be refused");
    };
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].host, next.address());
    assert!(matches!(&refusals[0].why, Refused::Changed));
    assert_eq!(bench.serial(), 11);
    assert_eq!(fs::read(&kept).unwrap(), kept_before);
    assert_eq!(first.paths(), pair);
    assert_eq!(next.paths(), pair);
    assert_eq!(other.paths(), NO_PATHS);

    fs::create_dir_all(bench.folder.path().join("list.json.tmp")).unwrap();
    let mut blocked = list(13);
    blocked["hosts"] = json!([other.address()]);
    next.put_list("sixstar.json", &blocked, &bench.key);
    bench.updates.check_now();
    let Checked::Refused(refusals) = bench.checked() else {
        panic!("an unwritable successor must be refused");
    };
    assert_eq!(refusals.len(), 1);
    assert_eq!(refusals[0].host, next.address());
    assert!(matches!(&refusals[0].why, Refused::NotKept { .. }));
    assert_eq!(bench.serial(), 11);
    assert_eq!(fs::read(&kept).unwrap(), kept_before);
    assert_eq!(first.paths(), pair);
    assert_eq!(next.paths(), pair.repeat(2));
    assert_eq!(other.paths(), NO_PATHS);

    fs::remove_dir(bench.folder.path().join("list.json.tmp")).unwrap();
    next.put_list("sixstar.json", &list(14), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 14);
    assert_eq!(
        bench.updates.with_lists(|lists| lists.hosts().to_vec()),
        [next.address()]
    );
    assert_eq!(first.paths(), pair);
    assert_eq!(next.paths(), pair.repeat(3));
    assert_eq!(other.paths(), NO_PATHS);
}

#[test]
fn a_list_without_signed_hosts_falls_back_to_the_default_hosts() {
    let personal = Host::new();
    let bench = Bench::new(&[], false, DAY);
    assert_eq!(
        bench.updates.with_lists(|lists| lists.hosts().to_vec()),
        Vec::<String>::new(),
        "the fixture list names no signed hosts"
    );
    let started = bench.updates.start_inputs();
    assert!(!started.daily);
    assert_eq!(started.hosts, FOUR_HOSTS.map(str::to_owned));
    bench.updates.set_hosts(vec![personal.address()]);
    let with_personal = bench.updates.start_inputs();
    assert_eq!(
        with_personal.hosts,
        [
            personal.address(),
            FOUR_HOSTS[0].to_owned(),
            FOUR_HOSTS[1].to_owned(),
            FOUR_HOSTS[2].to_owned(),
            FOUR_HOSTS[3].to_owned()
        ]
    );
    assert_eq!(personal.paths(), NO_PATHS);
}

#[test]
fn a_hostless_list_keeps_the_four_built_in_hosts() {
    let folder = Scratch::new("hostless-four");
    let key = Key::new();
    let mut built_in = list(10);
    built_in["hosts"] = json!(FOUR_HOSTS);
    let built_in_text = built_in.to_string();
    let mut lists = Lists::open_from(folder.path(), &key.public, &built_in_text).unwrap();
    assert_eq!(
        lists.hosts().to_vec(),
        FOUR_HOSTS.map(str::to_owned).to_vec()
    );
    let text = list(11).to_string();
    assert_eq!(
        lists
            .accept(text.as_bytes(), &key.sign(text.as_bytes()))
            .unwrap(),
        Accepted::New
    );
    assert_eq!(lists.current().hosts, Vec::<String>::new());
    assert_eq!(
        lists.hosts().to_vec(),
        FOUR_HOSTS.map(str::to_owned).to_vec()
    );
    let restarted = Lists::open_from(folder.path(), &key.public, &built_in_text).unwrap();
    assert_eq!(
        restarted.hosts().to_vec(),
        FOUR_HOSTS.map(str::to_owned).to_vec()
    );
}

/// The list bytes of `hosts`, verbatim as the tests' launcher opens them.
fn built_in_with(hosts: &[String]) -> String {
    let mut value = list(10);
    value["hosts"] = json!(hosts);
    value.to_string()
}

/// A host that serves the list in use, signed by `key`, so its answer is unchanged.
fn serve_unchanged(host: &Host, text: &str, key: &Key) {
    host.put("sixstar.json", text.as_bytes());
    host.put("sixstar.json.minisig", &key.sign(text.as_bytes()));
}

#[test]
fn a_newer_list_is_accepted_from_each_host_shape_alone() {
    let did = "5xv2vone2lb35c4z3i5goi36";
    let shapes = [
        String::new(),
        format!("xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A{did}&ref=list&path="),
        "project/uwuclxdy/sixstar-list/blob/raw?file=".to_owned(),
    ];
    for shape in shapes {
        let host = Host::new();
        let base = format!("{}{shape}", host.address());
        let bench = Bench::new(std::slice::from_ref(&base), false, DAY);
        host.put_list(&format!("{shape}sixstar.json"), &list(11), &bench.key);
        bench.updates.check_now();
        assert!(matches!(bench.checked(), Checked::New(_)), "{base}");
        assert_eq!(bench.serial(), 11, "{base}");
        assert_eq!(
            host.paths(),
            [
                format!("/{shape}sixstar.json"),
                format!("/{shape}sixstar.json.minisig")
            ],
            "{base}"
        );
    }
}

#[test]
fn a_redirecting_host_is_left_and_the_next_one_is_asked() {
    let good = Host::new();
    let target = format!("{}sixstar.json", good.address());
    let moved = Host::answering(move |_, stream| {
        let location = format!("Location: {target}\r\nContent-Length: 0\r\n");
        Some(head(stream, "302 Found", &location))
    });
    let bench = Bench::new(&[moved.address(), good.address()], false, DAY);
    good.put_list("sixstar.json", &list(12), &bench.key);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 12);
    assert_eq!(moved.paths(), ["/sixstar.json"]);
    assert_eq!(good.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);
}

#[test]
fn with_four_hosts_up_only_the_first_two_are_asked_and_a_newer_second_is_taken() {
    let pair = ["/sixstar.json", "/sixstar.json.minisig"];
    let up: Vec<Host> = (0..4).map(|_| Host::new()).collect();
    let hosts: Vec<String> = up.iter().map(Host::address).collect();
    let bench = Bench::new(&hosts, false, DAY);
    let text = built_in_with(&hosts);
    for host in &up {
        serve_unchanged(host, &text, &bench.key);
    }

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
    assert_eq!(up[0].paths(), pair);
    assert_eq!(up[1].paths(), pair);
    assert_eq!(up[2].paths(), NO_PATHS);
    assert_eq!(up[3].paths(), NO_PATHS);

    // An unchanged first host and a newer second: it is taken and the rest stay unasked.
    up[1].put_list("sixstar.json", &list(11), &bench.key);
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
    assert_eq!(up[0].paths(), pair.repeat(2));
    assert_eq!(up[1].paths(), pair.repeat(2));
    assert_eq!(up[2].paths(), NO_PATHS);
    assert_eq!(up[3].paths(), NO_PATHS);
}

#[test]
fn a_failed_host_pushes_the_stop_to_the_next_two() {
    let pair = ["/sixstar.json", "/sixstar.json.minisig"];

    // The first down: the second and third answer.
    let up: Vec<Host> = (0..3).map(|_| Host::new()).collect();
    let hosts = vec![gone(), up[0].address(), up[1].address(), up[2].address()];
    let bench = Bench::new(&hosts, false, DAY);
    let text = built_in_with(&hosts);
    for host in &up {
        serve_unchanged(host, &text, &bench.key);
    }
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
    assert_eq!(up[0].paths(), pair);
    assert_eq!(up[1].paths(), pair);
    assert_eq!(up[2].paths(), NO_PATHS);

    // The first two down: the third and fourth answer.
    let up: Vec<Host> = (0..2).map(|_| Host::new()).collect();
    let hosts = vec![gone(), gone(), up[0].address(), up[1].address()];
    let bench = Bench::new(&hosts, false, DAY);
    let text = built_in_with(&hosts);
    for host in &up {
        serve_unchanged(host, &text, &bench.key);
    }
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
    assert_eq!(up[0].paths(), pair);
    assert_eq!(up[1].paths(), pair);
}

#[test]
fn with_one_personal_host_up_it_and_github_alone_are_asked() {
    let official: Vec<Host> = (0..4).map(|_| Host::new()).collect();
    let hosts: Vec<String> = official.iter().map(Host::address).collect();
    let bench = Bench::new(&hosts, false, DAY);
    let personal = Host::new();
    bench.updates.set_hosts(vec![personal.address()]);
    let text = built_in_with(&hosts);
    for host in &official {
        serve_unchanged(host, &text, &bench.key);
    }
    serve_unchanged(&personal, &text, &bench.key);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
    assert_eq!(personal.paths(), ["/sixstar.json", "/sixstar.json.minisig"]);
    assert_eq!(
        official[0].paths(),
        ["/sixstar.json", "/sixstar.json.minisig"]
    );
    for host in &official[1..] {
        assert_eq!(host.paths(), NO_PATHS);
    }
}

/// The same host added twice in Sources stays twice in the settings file; a check asks it once,
/// so the next host's newer list is taken.
#[test]
fn a_host_added_twice_to_sources_is_asked_once_and_the_settings_keep_both() {
    let pair = ["/sixstar.json", "/sixstar.json.minisig"];
    let folder = Scratch::new("source-host-twice");
    let key = Key::new();
    let (first, second) = (Host::new(), Host::new());
    let mut settings = Settings::default();
    settings
        .sources
        .add_host(&first.address())
        .expect("a first host");
    settings
        .sources
        .add_host(&first.address())
        .expect("the same host again");
    settings.save(folder.path()).expect("save the settings");
    let saved = fs::read(folder.path().join("settings.json")).expect("the settings bytes");
    let loaded = Settings::load(folder.path());
    assert!(loaded.unreadable.is_none());
    assert_eq!(
        loaded.settings.sources.hosts(),
        [first.address(), first.address()],
        "the settings keep both entries"
    );
    let personal: Vec<String> = loaded
        .settings
        .sources
        .valid_hosts()
        .map(str::to_owned)
        .collect();
    assert_eq!(personal, [first.address(), first.address()]);

    let hosts = vec![first.address(), second.address()];
    let built_in_text = built_in_with(&hosts);
    let lists = Lists::open_from(folder.path(), &key.public, &built_in_text).unwrap();
    let (sender, events) = std::sync::mpsc::channel();
    let told = move |event: Event| {
        if let Err(_gone) = sender.send(event) {}
    };
    let updates = Updates::start_with_hosts(
        lists,
        folder.path(),
        Some(CardMaker::Amd),
        false,
        personal,
        told,
    )
    .unwrap();
    assert_eq!(updates.start_inputs().hosts, hosts);
    serve_unchanged(&first, &built_in_text, &key);
    second.put_list("sixstar.json", &list(11), &key);

    updates.check_now();
    loop {
        match events.recv_timeout(PATIENCE) {
            Ok(Event::Checking) => {}
            Ok(Event::Checked(Checked::New(_))) => break,
            Ok(other) => panic!("unexpected event: {other:?}"),
            Err(error) => panic!("no check ended: {error}"),
        }
    }
    assert_eq!(updates.with_lists(|lists| lists.current().serial), 11);
    assert_eq!(first.paths(), pair);
    assert_eq!(second.paths(), pair);
    assert_eq!(
        fs::read(folder.path().join("settings.json")).expect("the settings bytes"),
        saved,
        "a check leaves the settings alone"
    );
}

/// A personal host that is one of the signed list's own is asked once, at the person's place, and
/// the next signed host is still asked.
#[test]
fn a_personal_host_named_among_the_signed_hosts_is_asked_once_at_its_place() {
    let pair = ["/sixstar.json", "/sixstar.json.minisig"];
    let (first, second) = (Host::new(), Host::new());
    let hosts = vec![first.address(), second.address()];
    let bench = Bench::new(&hosts, false, DAY);
    let text = built_in_with(&hosts);
    serve_unchanged(&first, &text, &bench.key);
    second.put_list("sixstar.json", &list(11), &bench.key);
    bench.updates.set_hosts(vec![first.address()]);

    assert_eq!(bench.updates.start_inputs().hosts, hosts);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11, "the second host's newer list");
    assert_eq!(first.paths(), pair, "the doubled host is asked once");
    assert_eq!(second.paths(), pair);
}

/// The first of several spellings whose requests are the same is asked, and a folder in another
/// letter case is an address of its own; what `https_host_base` takes decides the rest. In the test
/// build `is_host_base` also takes the local server's `http://127.0.0.1:<port>/` bases; for an
/// `https://` address it is `https_host_base` as shipped.
#[test]
fn one_address_spelled_another_way_is_asked_once() {
    let upper_github = "https://RAW.githubusercontent.com/cld0x67/sixstar/list/";
    let mirror_upper = "https://Mirror.Example/list/";
    let mirror_lower = "https://mirror.example/list/";
    let other_folder = "https://mirror.example/List/";
    for good in [
        upper_github,
        mirror_upper,
        mirror_lower,
        FOUR_HOSTS[2],
        FOUR_HOSTS[3],
    ] {
        assert!(is_host_base(good), "{good}");
    }
    for bad in [
        "https://mirror.example/list",
        "https://api.tangled.org/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=/",
        "https://gitflic.ru/project/uwuclxdy/sixstar-list/blob/raw?file=/",
        "https://API.TANGLED.ORG/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A5xv2vone2lb35c4z3i5goi36&ref=list&path=",
    ] {
        assert!(!is_host_base(bad), "{bad}");
    }

    let bench = Bench::new(&[], false, DAY);
    bench.updates.set_hosts(vec![
        upper_github.to_owned(),
        FOUR_HOSTS[0].to_owned(),
        mirror_upper.to_owned(),
        mirror_lower.to_owned(),
        "https://mirror.example/./list/".to_owned(),
        other_folder.to_owned(),
        "https://mirror.example/list".to_owned(),
    ]);
    assert_eq!(
        bench.updates.start_inputs().hosts,
        [
            upper_github.to_owned(),
            mirror_upper.to_owned(),
            other_folder.to_owned(),
            FOUR_HOSTS[1].to_owned(),
            FOUR_HOSTS[2].to_owned(),
            FOUR_HOSTS[3].to_owned(),
        ]
    );
}

#[test]
fn a_host_without_a_valid_answer_does_not_count_toward_the_two() {
    let pair = ["/sixstar.json", "/sixstar.json.minisig"];
    for kind in ["unanswered", "bad signature", "unreadable", "newer format"] {
        let bad = Host::new();
        let up: Vec<Host> = (0..2).map(|_| Host::new()).collect();
        let newer = Host::new();
        let hosts = vec![
            bad.address(),
            up[0].address(),
            up[1].address(),
            newer.address(),
        ];
        let bench = Bench::new(&hosts, false, DAY);
        let text = built_in_with(&hosts);
        for host in &up {
            serve_unchanged(host, &text, &bench.key);
        }
        newer.put_list("sixstar.json", &list(12), &bench.key);
        match kind {
            "unanswered" => {}
            "bad signature" => {
                bad.put("sixstar.json", list(10).to_string().as_bytes());
                bad.put("sixstar.json.minisig", b"not a signature");
            }
            "unreadable" => {
                bad.put("sixstar.json", b"not json");
                bad.put("sixstar.json.minisig", &bench.key.sign(b"not json"));
            }
            "newer format" => {
                let mut future = list(11);
                future["format"] = json!(2);
                bad.put_list("sixstar.json", &future, &bench.key);
            }
            _ => unreachable!(),
        }

        bench.updates.check_now();
        assert!(!matches!(bench.checked(), Checked::New(_)), "{kind}");
        assert_eq!(bench.serial(), 10, "{kind}");
        assert_eq!(up[0].paths(), pair, "{kind}");
        assert_eq!(up[1].paths(), pair, "{kind}");
        assert_eq!(newer.paths(), NO_PATHS, "{kind}");
        assert!(!bad.paths().is_empty(), "{kind}");
    }
}

#[test]
fn an_older_list_and_another_with_the_same_serial_count_as_valid_answers() {
    let pair = ["/sixstar.json", "/sixstar.json.minisig"];
    let (older, twin, newer) = (Host::new(), Host::new(), Host::new());
    let hosts = [older.address(), twin.address(), newer.address()];
    let bench = Bench::new(&hosts, false, DAY);
    older.put_list("sixstar.json", &list(9), &bench.key);
    let mut same = list(10);
    same["launcher"]["news"] = "Another sentence.".into();
    twin.put_list("sixstar.json", &same, &bench.key);
    newer.put_list("sixstar.json", &list(11), &bench.key);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
    assert_eq!(bench.serial(), 10);
    assert_eq!(older.paths(), pair);
    assert_eq!(twin.paths(), pair);
    assert_eq!(newer.paths(), NO_PATHS);
}
