//! The accepted list on disk.

use std::fs;
use std::thread;

use serde_json::{Value, json};
use sixstar::engine::list::{Accepted, Lists, Refused};

use crate::bench::{Bench, Folder, Key, build, curated, kept, list, open};

#[test]
fn accepted_list_is_there_after_a_restart() {
    let mut bench = Bench::new();
    bench.accept(&list(11)).unwrap();
    let before = bench.lists.current().clone();
    bench.restart();
    assert!(bench.lists.refused_at_start().is_none());
    assert_eq!(bench.lists.current(), &before);
}

/// What a newer list offers comes with the list alone, and a refused one changes none of it.
#[test]
fn refused_list_keeps_the_offer_of_the_last_accepted_one() {
    let offer = |lists: &Lists| {
        let current = lists.current();
        let builds: Vec<(String, String)> = current
            .builds
            .iter()
            .map(|build| (build.id.clone(), build.repository.clone()))
            .collect();
        let mods: Vec<String> = current.mods.iter().map(|entry| entry.id.clone()).collect();
        (builds, mods)
    };
    let text = str::to_owned;
    let mut bench = Bench::new();
    let mut first = list(11);
    first["builds"] = json!([build("fast")]);
    first["mods"] = json!([curated("trainer")]);
    bench.accept(&first).unwrap();
    let first_offer = (
        vec![(text("fast"), text("https://forge.example/maker/fast"))],
        vec![text("trainer")],
    );
    assert_eq!(offer(&bench.lists), first_offer);

    let mut moved = list(12);
    moved["builds"] = json!([build("fast")]);
    moved["builds"][0]["repository"] = "https://mirror.example/maker/fast".into();
    let moved_text = moved.to_string();
    let foreign = Key::new().sign(moved_text.as_bytes());
    let refused = bench.lists.accept(moved_text.as_bytes(), &foreign);
    assert!(matches!(refused, Err(Refused::ForeignKey)), "{refused:?}");
    assert_eq!(offer(&bench.lists), first_offer);
    bench.restart();
    assert_eq!(offer(&bench.lists), first_offer);

    assert_eq!(bench.accept(&moved).unwrap(), Accepted::New);
    bench.restart();
    let moved_offer = (
        vec![(text("fast"), text("https://mirror.example/maker/fast"))],
        vec![],
    );
    assert_eq!(offer(&bench.lists), moved_offer);
}

#[test]
fn first_start_writes_nothing() {
    let bench = Bench::new();
    assert!(bench.lists.refused_at_start().is_none());
    assert_eq!(bench.lists.current().serial, 10);
    assert_eq!(fs::read_dir(bench.folder.path()).unwrap().count(), 0);
}

/// A reader sees the folder in every state a kill could leave it in, page cache included.
#[test]
fn every_moment_of_a_write_leaves_a_whole_list() {
    let mut bench = Bench::new();
    let lists: Vec<_> = (11..41)
        .map(|serial| {
            let mut long = list(serial);
            long["padding"] = "x".repeat(900_000).into();
            let long = long.to_string();
            let signature = bench.key.sign(long.as_bytes());
            (long, signature)
        })
        .collect();
    let (folder, key) = (&bench.folder, &bench.key);
    let writer = &mut bench.lists;
    let mut seen = Vec::new();
    thread::scope(|scope| {
        let writing = scope.spawn(move || {
            for (list, signature) in &lists {
                writer.accept(list.as_bytes(), signature).unwrap();
            }
        });
        while !writing.is_finished() {
            let reader = open(folder, key);
            assert!(reader.refused_at_start().is_none());
            seen.push(reader.current().serial);
        }
    });
    assert!(seen.is_sorted(), "{seen:?}");
    assert!(seen.len() > 5, "{seen:?}");
    bench.restart();
    assert_eq!(bench.lists.current().serial, 40);
}

#[test]
fn half_written_list_of_a_killed_launcher_is_in_nobodys_way() {
    let mut bench = Bench::new();
    bench.accept(&list(11)).unwrap();
    fs::write(bench.folder.path().join("list.json.tmp"), b"[{\"list\":\"{").unwrap();
    bench.restart();
    assert!(bench.lists.refused_at_start().is_none());
    assert_eq!(bench.lists.current().serial, 11);
    assert_eq!(bench.accept(&list(12)).unwrap(), Accepted::New);
    bench.restart();
    assert_eq!(bench.lists.current().serial, 12);
}

#[test]
fn a_list_of_a_thousand_mods_of_real_length_is_read_kept_and_read_again() {
    let mut bench = Bench::new();
    let mut full = list(11);
    full["mods"] = (0..1024)
        .map(|n| {
            let mut entry = curated(&format!("m{n}"));
            let installed: Vec<String> = (0..40)
                .map(|k| format!("m{n}/folder{k}/file{k}.txt"))
                .collect();
            entry["files"][0]["installed"] = json!(installed);
            entry["group"] = json!("Gameplay");
            entry["maker"] = json!("Maker Name");
            entry
        })
        .collect();
    let text = full.to_string();
    assert!(
        text.len() > 1 << 20,
        "the test list is not over the old limit"
    );
    let signature = bench.key.sign(text.as_bytes());
    assert_eq!(
        bench.lists.accept(text.as_bytes(), &signature).unwrap(),
        Accepted::New
    );
    assert_eq!(bench.lists.current().mods.len(), 1024);
    bench.restart();
    assert!(bench.lists.refused_at_start().is_none());
    assert_eq!(bench.lists.current().serial, 11);
    assert_eq!(bench.lists.current().mods.len(), 1024);
}

#[test]
fn kept_list_that_changed_on_disk_does_not_count() {
    let mut bench = Bench::new();
    bench.accept(&list(11)).unwrap();
    let good: Value = serde_json::from_slice(&fs::read(kept(&bench.folder)).unwrap()).unwrap();
    let text = good[0]["list"].as_str().unwrap();
    let signature = good[0]["signature"].as_str().unwrap();
    let foreign = Key::new().sign(text.as_bytes());
    let foreign = String::from_utf8(foreign).unwrap();

    let link = |list: &str, signature: &str| json!([{ "list": list, "signature": signature }]);
    let not_signed = "the list is not the one that was signed";
    let cases = [
        (
            link(&text.replace("0.2.0", "0.2.1"), signature),
            not_signed.to_owned(),
        ),
        (
            link(text, &foreign),
            "the list is signed with a key this launcher does not trust".to_owned(),
        ),
        (link(text, ""), "the list has no signature".to_owned()),
    ];
    for (changed, reason) in cases {
        fs::write(kept(&bench.folder), changed.to_string()).unwrap();
        bench.restart();
        let refused = bench.lists.refused_at_start().unwrap().to_string();
        assert_eq!(refused, reason);
        assert_eq!(bench.lists.current().serial, 10, "{reason}");
    }

    let whole = good.to_string();
    let half = &whole.as_bytes()[..whole.len() / 2];
    for (case, bytes) in [
        ("cut", half),
        ("empty", b""),
        ("no list in it", b"[]"),
        ("not text", &[0xff; 64]),
        ("endless", &vec![b' '; 8 * (4 << 20) + 1]),
    ] {
        fs::write(kept(&bench.folder), bytes).unwrap();
        bench.restart();
        let refused = bench.lists.refused_at_start();
        assert!(
            matches!(refused, Some(Refused::KeptUnreadable { .. })),
            "{case}: {refused:?}"
        );
        assert_eq!(bench.lists.current().serial, 10, "{case}");
    }

    assert_eq!(bench.accept(&list(12)).unwrap(), Accepted::New);
    bench.restart();
    assert!(bench.lists.refused_at_start().is_none());
    assert_eq!(bench.lists.current().serial, 12);
}

#[test]
fn changed_handover_on_disk_takes_its_followers_along() {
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

    let file = fs::read_to_string(kept(&bench.folder)).unwrap();
    let changed = file.replacen("0.2.0", "0.2.1", 1);
    assert_ne!(file, changed);
    fs::write(kept(&bench.folder), changed).unwrap();
    bench.restart();
    assert!(matches!(
        bench.lists.refused_at_start(),
        Some(Refused::ForeignKey)
    ));
    assert_eq!(bench.lists.current().serial, 10);
}

#[test]
fn naming_the_same_next_key_again_keeps_one_list() {
    let mut bench = Bench::new();
    let mut sizes = Vec::new();
    for serial in 11..14 {
        let mut same = list(serial);
        same["next_key"] = bench.key.public.clone().into();
        bench.accept(&same).unwrap();
        sizes.push(fs::metadata(kept(&bench.folder)).unwrap().len());
    }
    assert_eq!(sizes, [sizes[0]; 3]);
}

#[test]
fn only_the_last_host_proof_survives_hostless_updates() {
    let mut bench = Bench::new();
    let mut named = list(11);
    named["hosts"] = json!(["https://next.example/list/"]);
    bench.accept(&named).unwrap();
    let path = kept(&bench.folder);
    let records = || -> Vec<Value> { serde_json::from_slice(&fs::read(&path).unwrap()).unwrap() };
    let proof = records()[0].clone();
    for serial in 12..16 {
        let plain = list(serial);
        bench.accept(&plain).unwrap();
        let saved = records();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0], proof);
        assert_eq!(saved[1]["list"], plain.to_string());
        bench.restart();
        assert_eq!(bench.lists.current().serial, serial);
        assert_eq!(bench.lists.current().hosts, Vec::<String>::new());
    }
    let mut changed = list(16);
    changed["hosts"] = json!(["https://replacement.example/list/"]);
    bench.accept(&changed).unwrap();
    let saved = records();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0]["list"], changed.to_string());
}

#[test]
fn list_that_cannot_be_kept_does_not_count() {
    let (parent, key) = (Folder::new(), Key::new());
    let file = parent.path().join("file");
    fs::write(&file, b"in the way").unwrap();
    let built_in = list(10).to_string();
    let mut lists = Lists::open_from(&file, &key.public, &built_in).unwrap();
    let text = list(11).to_string();
    let refused = lists.accept(text.as_bytes(), &key.sign(text.as_bytes()));
    assert!(
        matches!(refused, Err(Refused::NotKept { .. })),
        "{refused:?}"
    );
    assert_eq!(lists.current().serial, 10);
}

#[test]
fn newer_of_the_kept_and_the_built_in_list_is_used() {
    let mut bench = Bench::new();
    bench.accept(&list(20)).unwrap();
    for (built_in, used) in [(19, 20), (20, 20), (21, 21)] {
        let lists = Lists::open_from(
            bench.folder.path(),
            &bench.key.public,
            &list(built_in).to_string(),
        )
        .unwrap();
        assert!(lists.refused_at_start().is_none());
        assert_eq!(lists.current().serial, used);
    }
}

#[cfg(unix)]
#[test]
fn link_with_the_temporary_name_is_replaced_and_never_followed() {
    let mut bench = Bench::new();
    let persons = Folder::new();
    let file = persons.path().join("file");
    fs::write(&file, "the only copy").unwrap();
    std::os::unix::fs::symlink(&file, bench.folder.path().join("list.json.tmp")).unwrap();
    assert_eq!(bench.accept(&list(11)).unwrap(), Accepted::New);
    let after = fs::read_to_string(&file).unwrap();
    assert!(after == "the only copy", "the person's file was written");
    assert!(fs::symlink_metadata(kept(&bench.folder)).unwrap().is_file());
    bench.restart();
    assert_eq!(bench.lists.current().serial, 11);
}

/// A pipe or a device at the kept file's name would hold the start forever or never end.
#[cfg(unix)]
#[test]
fn kept_list_that_is_no_plain_file_is_refused_at_once() {
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;

    let key = Key::new();
    let pipe = Folder::new();
    let status = Command::new("mkfifo").arg(kept(&pipe)).status().unwrap();
    assert!(status.success());
    let device = Folder::new();
    std::os::unix::fs::symlink("/dev/zero", kept(&device)).unwrap();
    for folder in [&pipe, &device] {
        let (path, public) = (folder.path().to_owned(), key.public.clone());
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let lists = Lists::open_from(&path, &public, &list(10).to_string()).unwrap();
            let refused = lists.refused_at_start().map(ToString::to_string);
            sender.send((refused, lists.current().serial)).unwrap();
        });
        let (refused, serial) = receiver
            .recv_timeout(Duration::from_secs(20))
            .expect("the start waited on the kept file");
        let file = kept(folder).display().to_string();
        let reason = format!("the kept list {file} cannot be read: it is not a plain file");
        assert_eq!((refused, serial), (Some(reason), 10));
    }
}

#[cfg(unix)]
#[test]
fn kept_list_is_for_its_user_alone() {
    use std::os::unix::fs::PermissionsExt;

    let (parent, key) = (Folder::new(), Key::new());
    let folder = parent.path().join("new/sixstar");
    let built_in = list(10).to_string();
    let mut lists = Lists::open_from(&folder, &key.public, &built_in).unwrap();
    let text = list(11).to_string();
    lists
        .accept(text.as_bytes(), &key.sign(text.as_bytes()))
        .unwrap();
    let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(folder.clone()), 0o700);
    assert_eq!(mode(folder.join("list.json")), 0o600);
}
