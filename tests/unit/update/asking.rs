//! When the hosts are asked, what goes out, and what their answers become.

use std::thread;

use super::*;

const DAY: Duration = Duration::from_hours(24);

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
fn the_second_host_is_asked_only_when_the_first_sent_no_list_that_counts() {
    let (first, second) = (Host::new(), Host::new());
    let bench = Bench::new(&[first.address(), second.address()], false, DAY);
    first.put_list("sixstar.json", &list(11), &bench.key);
    second.put_list("sixstar.json", &list(12), &bench.key);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 11);
    assert_eq!(second.paths(), NO_PATHS);

    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::UpToDate { .. }));
    assert_eq!(second.paths(), NO_PATHS);

    first.put("sixstar.json", list(13).to_string().as_bytes());
    bench.updates.check_now();
    assert!(matches!(bench.checked(), Checked::New(_)));
    assert_eq!(bench.serial(), 12, "the second host's list");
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
    let good = Host::new();
    let target = format!("{}sixstar.json", good.address());
    let moved = Host::answering(move |_, stream| {
        let location = format!("Location: {target}\r\nContent-Length: 0\r\n");
        Some(head(stream, "302 Found", &location))
    });
    let bench = Bench::new(&[moved.address()], false, DAY);
    good.put_list("sixstar.json", &list(11), &bench.key);

    bench.updates.check_now();
    let Checked::NoAnswer { hosts, .. } = bench.checked() else {
        panic!("a host that only points elsewhere sent no list");
    };
    let expected = Unanswered {
        host: moved.address(),
        detail: format!("{}sixstar.json answered 302", moved.address()),
    };
    assert_eq!(hosts, [expected]);
    assert_eq!(good.paths(), NO_PATHS);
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
