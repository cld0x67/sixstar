//! Whose list counts, and from when on.

use serde_json::{Value, json};
use sixstar::engine::list::{Accepted, Lists, Refused};

use crate::bench::{Bench, Folder, Key, build, curated, list, open, real_minisign};

#[test]
fn list_signed_by_the_real_tool_is_accepted() {
    let mut bench = Bench::new();
    assert_eq!(bench.accept(&list(11)).unwrap(), Accepted::New);
    assert_eq!(bench.lists.current().serial, 11);
    assert_eq!(bench.accept(&list(11)).unwrap(), Accepted::Unchanged);
    assert_eq!(bench.lists.current().serial, 11);
}

#[test]
fn each_untrusted_list_is_refused_for_its_own_reason() {
    let mut bench = Bench::new();
    bench.accept(&list(20)).unwrap();
    let new = list(21).to_string().into_bytes();
    let signature = bench.key.sign(&new);
    let mut changed = new.clone();
    let last = changed.len() - 2;
    changed[last] = b' ';
    let mut other_comment = signature.clone();
    let place = other_comment.windows(5).position(|five| five == b"file:");
    other_comment[place.unwrap()] = b'F';
    let older = list(19).to_string().into_bytes();
    let mut twin = list(20);
    twin["launcher"]["version"] = "0.3.0".into();
    let twin = twin.to_string().into_bytes();

    let unreadable = "the signature of the list cannot be read";
    let foreign = "the list is signed with a key this launcher does not trust";
    let not_signed = "the list is not the one that was signed";
    let cases = [
        ("missing", &new, vec![], "the list has no signature"),
        ("blank", &new, b" \n".to_vec(), "the list has no signature"),
        ("garbage", &new, b"<html>404</html>".to_vec(), unreadable),
        ("cut", &new, signature[..100].to_vec(), unreadable),
        ("not text", &new, vec![0xff; 300], unreadable),
        ("endless", &new, vec![b'A'; 1 << 20], unreadable),
        ("foreign", &new, Key::new().sign(&new), foreign),
        (
            "legacy",
            &new,
            bench.key.sign_with(&new, &["-l"]),
            unreadable,
        ),
        ("other kind", &new, Key::slh_dsa().sign(&new), foreign),
        ("one byte changed", &changed, signature.clone(), not_signed),
        ("comment changed", &new, other_comment, not_signed),
        (
            "older",
            &older,
            bench.key.sign(&older),
            "the list has number 19, older than number 20 in use",
        ),
        (
            "same number",
            &twin,
            bench.key.sign(&twin),
            "the list differs from the one in use but has the same number 20",
        ),
    ];
    for (case, list, signature, reason) in cases {
        let refused = bench.lists.accept(list, &signature).unwrap_err();
        assert_eq!(refused.to_string(), reason, "{case}");
        assert_eq!(bench.lists.current().serial, 20, "{case}");
        bench.restart();
        assert!(bench.lists.refused_at_start().is_none(), "{case}");
        assert_eq!(bench.lists.current().serial, 20, "{case}");
    }
    assert_eq!(
        bench.lists.accept(&new, &signature).unwrap(),
        Accepted::New,
        "the control"
    );
}

/// The builds and mods of a list count only under its signature and its number, as the rest of it
/// does.
#[test]
fn the_hosts_count_only_as_signed() {
    let mut bench = Bench::new();
    let mut listed = list(11);
    listed["hosts"] = json!(["https://one.example/list/"]);
    let bytes = listed.to_string().into_bytes();
    let signature = bench.key.sign(&bytes);
    let mut changed = listed;
    changed["hosts"] = json!(["https://two.example/list/"]);
    let changed = changed.to_string().into_bytes();

    let refused = bench.lists.accept(&changed, &signature).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "the list is not the one that was signed"
    );
    assert_eq!(bench.lists.current().serial, 10);
    assert_eq!(
        bench.lists.accept(&bytes, &signature).unwrap(),
        Accepted::New
    );
    assert_eq!(
        bench.lists.current().hosts,
        vec!["https://one.example/list/".to_owned()]
    );
}

#[test]
fn builds_and_mods_count_only_as_signed() {
    let offering = |serial: u64| {
        let mut list = list(serial);
        list["builds"] = json!([build("fast")]);
        list["mods"] = json!([curated("trainer")]);
        list["mods"][0]["files"][0]["sha256"] = "ab".repeat(32).into();
        list
    };
    let offer = |lists: &Lists| {
        let current = lists.current();
        (current.builds.clone(), current.mods.clone())
    };
    let mut bench = Bench::new();
    bench.accept(&offering(20)).unwrap();
    let accepted = offer(&bench.lists);
    assert_eq!(
        (accepted.0[0].repository.as_str(), accepted.1[0].id.as_str()),
        ("https://forge.example/maker/fast", "trainer")
    );

    let new = offering(21).to_string();
    let signature = bench.key.sign(new.as_bytes());
    let changed = |from: &str, to: &str| {
        assert_eq!((from.len(), new.matches(from).count()), (to.len(), 1));
        new.replacen(from, to, 1)
    };
    let moved = changed("maker/fast", "thief/fast");
    let summed = changed(&"ab".repeat(32), &"cd".repeat(32));
    let mut newer = offering(21);
    newer["format"] = 2.into();
    let newer = newer.to_string();
    let older = offering(19).to_string();
    let mut twin = offering(20);
    twin["builds"][0]["repository"] = "https://forge.example/thief/fast".into();
    let twin = twin.to_string();

    let not_signed = "the list is not the one that was signed";
    let cases = [
        ("a byte of a build", &moved, signature.clone(), not_signed),
        (
            "a byte of a mod's SHA-256",
            &summed,
            signature.clone(),
            not_signed,
        ),
        ("missing", &new, vec![], "the list has no signature"),
        (
            "foreign",
            &new,
            Key::new().sign(new.as_bytes()),
            "the list is signed with a key this launcher does not trust",
        ),
        (
            "newer format",
            &newer,
            bench.key.sign(newer.as_bytes()),
            "the list has format 2: a newer launcher is needed to read it",
        ),
        (
            "older",
            &older,
            bench.key.sign(older.as_bytes()),
            "the list has number 19, older than number 20 in use",
        ),
        (
            "same number, other build",
            &twin,
            bench.key.sign(twin.as_bytes()),
            "the list differs from the one in use but has the same number 20",
        ),
    ];
    for (case, list, signature, reason) in cases {
        let refused = bench.lists.accept(list.as_bytes(), &signature).unwrap_err();
        assert_eq!(refused.to_string(), reason, "{case}");
        assert_eq!(offer(&bench.lists), accepted, "{case}");
        bench.restart();
        assert!(bench.lists.refused_at_start().is_none(), "{case}");
        assert_eq!(offer(&bench.lists), accepted, "{case}");
    }
    let same = offering(20).to_string();
    let again = bench
        .lists
        .accept(same.as_bytes(), &bench.key.sign(same.as_bytes()));
    assert_eq!(again.unwrap(), Accepted::Unchanged);
    let taken = bench.lists.accept(new.as_bytes(), &signature);
    assert_eq!(taken.unwrap(), Accepted::New, "the control");
    assert_eq!(bench.lists.current().serial, 21);
}

#[test]
fn nothing_is_read_as_json_before_the_signature_holds() {
    let mut bench = Bench::new();
    let garbage = b"{ not json";
    let foreign = Key::new().sign(garbage);
    assert!(matches!(
        bench.lists.accept(garbage, &foreign),
        Err(Refused::ForeignKey)
    ));
    assert!(matches!(
        bench.lists.accept(garbage, b""),
        Err(Refused::NoSignature)
    ));
    let own = bench.key.sign(garbage);
    assert!(matches!(
        bench.lists.accept(garbage, &own),
        Err(Refused::Unreadable { .. })
    ));
}

#[test]
fn signed_list_that_is_no_text_is_refused() {
    let mut bench = Bench::new();
    let list = [0xff; 64];
    let refused = bench
        .lists
        .accept(&list, &bench.key.sign(&list))
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "the list cannot be read: invalid utf-8 sequence of 1 bytes from index 0"
    );
    assert_eq!(bench.lists.current().serial, 10);
}

/// The hosts keep every list that handed over to a new key; a launcher that missed them takes
/// them one key at a time.
#[test]
fn launcher_that_missed_key_changes_takes_the_handovers_in_order() {
    let mut bench = Bench::new();
    // The test signer without the tool makes Ed25519 keys only; a real `minisign` signs with
    // SLH-DSA too.
    let (second, third) = (
        Key::new(),
        if real_minisign() {
            Key::slh_dsa()
        } else {
            Key::new()
        },
    );
    let signed = |list: Value, key: &Key| {
        let text = list.to_string();
        let signature = key.sign(text.as_bytes());
        (text, signature)
    };
    let mut to_second = list(11);
    to_second["next_key"] = second.public.clone().into();
    let mut to_third = list(13);
    to_third["next_key"] = third.public.clone().into();
    let handovers = [signed(to_second, &bench.key), signed(to_third, &second)];
    let newest = signed(list(20), &third);
    let accept = |lists: &mut Lists, (text, signature): &(String, Vec<u8>)| {
        lists.accept(text.as_bytes(), signature)
    };

    let folder = Folder::new();
    let mut fresh = open(&folder, &bench.key);
    let refused = accept(&mut fresh, &handovers[1]).unwrap_err();
    assert!(matches!(refused, Refused::ForeignKey), "{refused}");
    assert_eq!(fresh.current().serial, 10);

    for (handover, trusted) in handovers.iter().zip([&bench.key, &second]) {
        assert_eq!(bench.lists.trusted_key(), trusted.public);
        let refused = accept(&mut bench.lists, &newest).unwrap_err();
        assert!(matches!(refused, Refused::ForeignKey), "{refused}");
        assert_eq!(accept(&mut bench.lists, handover).unwrap(), Accepted::New);
    }
    assert_eq!(bench.lists.trusted_key(), third.public);
    assert_eq!(accept(&mut bench.lists, &newest).unwrap(), Accepted::New);
    bench.restart();
    assert!(bench.lists.refused_at_start().is_none());
    assert_eq!(bench.lists.current().serial, 20);
    assert_eq!(bench.lists.trusted_key(), third.public);
    for (text, signature) in &handovers {
        let refused = bench.lists.accept(text.as_bytes(), signature).unwrap_err();
        assert!(matches!(refused, Refused::ForeignKey), "{refused}");
    }
    let after = signed(list(21), &third);
    assert_eq!(accept(&mut bench.lists, &after).unwrap(), Accepted::New);
    bench.restart();
    assert!(bench.lists.refused_at_start().is_none());
    assert_eq!(bench.lists.current().serial, 21);
}

#[test]
fn next_key_takes_over_for_good() {
    let mut bench = Bench::new();
    let (second, third) = (Key::new(), Key::new());
    let mut handover = list(11);
    handover["next_key"] = second.public.clone().into();
    bench.accept(&handover).unwrap();

    for restart in [false, true] {
        if restart {
            bench.restart();
        }
        assert_eq!(bench.lists.current().serial, 11);
        let refused = bench.accept(&list(12)).unwrap_err();
        assert!(
            matches!(refused, Refused::ForeignKey),
            "{restart}: {refused}"
        );
    }

    let mut again = list(13);
    again["next_key"] = third.public.clone().into();
    for (list, key) in [(list(12), &second), (again, &second), (list(14), &third)] {
        let text = list.to_string();
        let signature = key.sign(text.as_bytes());
        bench.lists.accept(text.as_bytes(), &signature).unwrap();
        bench.restart();
        assert!(bench.lists.refused_at_start().is_none());
        assert_eq!(bench.lists.current().serial, list["serial"]);
    }
    let last = list(15).to_string();
    for old in [&bench.key, &second] {
        let refused = bench
            .lists
            .accept(last.as_bytes(), &old.sign(last.as_bytes()))
            .unwrap_err();
        assert!(matches!(refused, Refused::ForeignKey), "{refused}");
    }
}

#[test]
fn next_key_of_the_built_in_list_counts() {
    let (folder, first, second) = (Folder::new(), Key::new(), Key::new());
    let mut built_in = list(10);
    built_in["next_key"] = second.public.clone().into();
    let mut lists = sixstar::engine::list::Lists::open_from(
        folder.path(),
        &first.public,
        &built_in.to_string(),
    )
    .unwrap();
    assert_eq!(lists.trusted_key(), second.public);
    let text = list(11).to_string();
    assert!(matches!(
        lists.accept(text.as_bytes(), &first.sign(text.as_bytes())),
        Err(Refused::ForeignKey)
    ));
    assert_eq!(
        lists
            .accept(text.as_bytes(), &second.sign(text.as_bytes()))
            .unwrap(),
        Accepted::New
    );
}

#[test]
fn launcher_built_with_the_second_key_keeps_the_list() {
    let mut bench = Bench::new();
    let second = Key::new();
    let mut handover = list(11);
    handover["next_key"] = second.public.clone().into();
    bench.accept(&handover).unwrap();
    let text = list(12).to_string();
    bench
        .lists
        .accept(text.as_bytes(), &second.sign(text.as_bytes()))
        .unwrap();

    let lists = open(&bench.folder, &second);
    assert!(lists.refused_at_start().is_none());
    assert_eq!(lists.current().serial, 12);
}

#[test]
fn list_with_an_unusable_next_key_is_refused() {
    for key in ["RWS", "not a key", "LARP"] {
        let mut broken = list(11);
        broken["next_key"] = key.into();
        assert_eq!(
            Bench::refuse(&broken),
            format!("the next_key entry of the list cannot be used: \"{key}\" is not a public key")
        );
    }
}
