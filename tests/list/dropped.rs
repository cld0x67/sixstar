//! The builds and mods a signed list drops, and what each entry hits.

use serde_json::{Value, json};
use sixstar::engine::builds::{OwnBuild, dropped};
use sixstar::engine::list::{Build, DroppedKind, List, Reason, Refused, System};

use crate::bench::{Bench, build, list};

const FAST: &str = "https://forge.example/maker/fast";

/// The list this launcher has after it took one that drops `entries` and offers `builds`.
fn read(entries: Value, builds: Value) -> List {
    let mut value = list(11);
    value["dropped"] = entries;
    value["builds"] = builds;
    Bench::read(&value)
}

fn malware() -> Value {
    json!({
        "kind": "build", "id": "fast", "repository": FAST, "reason": "malware",
        "text": "It reads your files.",
    })
}

fn installed(id: &str, repository: &str) -> Build {
    Build {
        id: id.to_owned(),
        name: id.to_owned(),
        line: String::new(),
        repository: repository.to_owned(),
        executable: "bin/fast.exe".to_owned(),
        tag_prefix: None,
        tag_suffix: None,
        other_suffixes: Vec::new(),
        archive_name: None,
        archive_parts: None,
        systems: vec![System::Linux],
        makers: Vec::new(),
        not_makers: Vec::new(),
        rules: sixstar::engine::list::Rules::default(),
        direct3d: None,
        engine: sixstar::engine::list::Engine::Larp,
    }
}

/// What `list` says of `build` at `version`: the reason and its sentence.
fn said(list: &List, build: &Build, version: &str) -> Option<(Reason, String)> {
    dropped(list, build, Some(version)).map(|entry| (entry.reason, entry.text))
}

#[test]
fn malware_is_blocked_whatever_else_of_its_entry_cannot_be_read() {
    let long = "x".repeat(301);
    for (field, value, part) in [
        ("zz_new", json!({"a": 1}), "dropped field"),
        ("text", json!(long), "dropped text"),
        ("text", json!("two\nlines"), "dropped text"),
        ("text", Value::Null, "dropped text"),
        ("repository", json!("fast"), "dropped repository"),
        ("repository", Value::Null, "dropped repository"),
        ("versions", json!([]), "dropped versions"),
        ("versions", json!("v1.2"), "dropped versions"),
        ("versions", json!(["v1.2", 3]), "dropped versions"),
    ] {
        let mut entry = malware();
        entry[field] = value.clone();
        let list = read(json!([entry]), json!([]));
        let (reason, text) = said(&list, &installed("fast", FAST), "v1.1").expect("an entry");
        assert_eq!(reason, Reason::Malware, "{field} {value}");
        // A sentence that cannot be shown is replaced by one of the program's own.
        let ours = text == "It reads your files.";
        assert_eq!(ours, field != "text", "{field} {value}: {text}");
        let shown = (1..=300).contains(&text.chars().count()) && !text.contains('\n');
        assert!(shown, "{field} {value}: {text:?}");
        let parts: Vec<&str> = list.left_out.iter().map(|fault| fault.part).collect();
        assert_eq!(parts, [part], "{field} {value}");
    }
    let mut bare = malware();
    let fields = bare.as_object_mut().expect("an object");
    fields.remove("text");
    fields.remove("repository");
    let list = read(json!([bare]), json!([]));
    let found = said(&list, &installed("fast", FAST), "v1.1");
    assert_eq!(found.map(|(reason, _)| reason), Some(Reason::Malware));
}

#[test]
fn an_entry_that_cannot_be_read_costs_neither_the_list_nor_another_entry() {
    let mut newer = malware();
    newer["reason"] = json!("haunted");
    let mut helper = malware();
    helper["kind"] = json!("helper");
    let mut wide = malware();
    wide["id"] = json!("wide");
    wide["repository"] = json!("https://forge.example/maker/wide");
    let list = read(json!([7, helper, wide, newer]), json!([build("other")]));
    assert_eq!((list.serial, list.builds.len()), (11, 1));
    // A reason only a newer launcher knows asks before a start instead of saying nothing.
    let found = said(&list, &installed("fast", FAST), "v1");
    assert_eq!(found.map(|(reason, _)| reason), Some(Reason::Broken));
    let wide = installed("wide", "https://forge.example/maker/wide");
    let found = said(&list, &wide, "v1");
    assert_eq!(found.map(|(reason, _)| reason), Some(Reason::Malware));

    for unreadable in [json!(null), json!({"id": "fast"}), json!("fast")] {
        let list = read(unreadable.clone(), json!([build("other")]));
        assert_eq!(list.dropped, [], "{unreadable}");
        assert_eq!((list.serial, list.builds.len()), (11, 1), "{unreadable}");
        assert_eq!(list.left_out.len(), 1, "{unreadable}");
    }

    let crowd: Vec<Value> = (0..501)
        .map(|number| {
            let mut entry = malware();
            entry["id"] = json!(format!("b{number}"));
            entry
        })
        .collect();
    let list = read(json!(crowd), json!([]));
    assert_eq!(list.dropped.len(), 500);
    assert_eq!(list.dropped[499].id, "b499");
}

#[test]
fn the_strictest_entry_counts_for_each_version_and_nothing_else_is_hit() {
    let mut second = malware();
    second["versions"] = json!(["v1.2"]);
    let mut gone = malware();
    gone["reason"] = json!("discontinued");
    gone["text"] = json!("Its maker stopped.");
    let fast = installed("fast", FAST);
    let blocked = Some((Reason::Malware, "It reads your files.".to_owned()));
    let stopped = Some((Reason::Discontinued, "Its maker stopped.".to_owned()));
    for entries in [json!([second, gone]), json!([gone, second])] {
        let list = read(entries, json!([]));
        assert_eq!(said(&list, &fast, "v1.2"), blocked);
        assert_eq!(said(&list, &fast, "v1.1"), stopped);
    }

    // The tag is the maker's own spelling, and the list goes on offering the build.
    let list = read(json!([second]), json!([build("fast")]));
    assert_eq!(said(&list, &fast, "v1.2"), blocked);
    assert_eq!(said(&list, &fast, "1.2"), None);
    assert_eq!(dropped(&list, &fast, None), None);

    // The other versions of a build no list names any more go on as discontinued ones.
    let list = read(json!([second]), json!([]));
    let found = said(&list, &fast, "v1.1").map(|(reason, _)| reason);
    assert_eq!(found, Some(Reason::Discontinued));
}

#[test]
fn a_dropped_repository_is_hit_under_every_id_and_spelling() {
    let own = |link: &str| {
        let entry = OwnBuild::new(link, true).expect("a repository link");
        entry.build().expect("its build")
    };
    let list = read(json!([malware()]), json!([build("other")]));
    for build in [
        installed("fast", "https://forge.example/else/where"),
        installed("other", FAST),
        own(FAST),
        own("https://forge.example/maker/fast/"),
        own("https://FORGE.example/maker/fast.git"),
        own("https://forge.example/Maker/Fast"),
    ] {
        let found = said(&list, &build, "v9").map(|(reason, _)| reason);
        assert_eq!(found, Some(Reason::Malware), "{build:?}");
    }
    // A link of the person's own that no entry names has nothing against it.
    for link in [
        "https://forge.example/maker/faster",
        "https://other.example/maker/fast",
    ] {
        assert_eq!(said(&list, &own(link), "v9"), None, "{link}");
    }
    // Entries about mods say nothing of builds.
    let mut entry = malware();
    entry["kind"] = json!("mod");
    let list = read(json!([entry]), json!([build("fast")]));
    assert_eq!(list.dropped[0].kind, DroppedKind::Mod);
    assert_eq!(said(&list, &installed("fast", FAST), "v1"), None);
}

#[test]
fn a_kept_list_goes_on_blocking_offline_and_an_older_one_lifts_nothing() {
    let mut bench = Bench::new();
    let mut value = list(12);
    value["dropped"] = json!([malware()]);
    bench.accept(&value).expect("a newer list");
    bench.restart();
    let refused = bench.accept(&list(11)).expect_err("an older list");
    assert!(matches!(refused, Refused::Older { .. }), "{refused}");
    let found = said(bench.lists.current(), &installed("fast", FAST), "v1");
    assert_eq!(found.map(|(reason, _)| reason), Some(Reason::Malware));
}
