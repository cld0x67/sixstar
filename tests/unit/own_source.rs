//! The builds a person adds by a repository link: the link's forms, the settings entry and its
//! file rule, which archive a release gives, which program it starts, the addresses taken, and
//! the one function that answers which build a start uses.

use serde_json::{Value, json};

use super::tests::{Answer, Forge};
use super::*;
use crate::engine::list::{CardMaker, Lists, System};
use crate::engine::state::{Folders, Section, Settings, State};
use crate::engine::update::Updates;

const KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
const FORGE: &str = "https://forge.example/maker/larp";
const DATE: &str = "2026-12-13T03:38:44Z";

fn built_in(folder: &Path) -> Updates {
    fs::create_dir_all(folder).expect("the updates folder");
    let list: Value = serde_json::from_str(include_str!("../../src/engine/list/built-in.json"))
        .expect("the built-in list");
    let lists = Lists::open_from(folder, KEY, &list.to_string()).expect("the list");
    Updates::start(lists, folder, None, false, |_| {}).expect("the update thread")
}

fn releases_path(repository: &str) -> String {
    let (host, rest) = repository
        .strip_prefix("https://")
        .expect("an https repository")
        .split_once('/')
        .expect("owner and name");
    if host == "github.com" {
        format!("/api.github.com/repos/{rest}/releases?per_page=30")
    } else {
        format!("/{host}/api/v1/repos/{rest}/releases?limit=30")
    }
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for &(name, content) in entries {
        let options = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
        archive.start_file(name, options).expect("pack a file");
        archive.write_all(content).expect("write a file");
    }
    archive.finish().expect("end the archive").into_inner()
}

fn served(forge: &Forge, name: &str, bytes: &[u8]) -> Value {
    forge.put(&format!("/files/{name}"), Answer::File(bytes.to_vec()));
    json!({
        "id": 7,
        "name": name,
        "size": bytes.len() as u64,
        "browser_download_url": forge.address(&format!("/files/{name}")),
    })
}

fn unserved(name: &str, size: u64) -> Value {
    json!({
        "id": 7,
        "name": name,
        "size": size,
        "browser_download_url": format!("https://files.example/{name}"),
    })
}

fn claimed(root: &Path) -> DataFolder {
    let game = root.join("game-folder");
    fs::create_dir_all(&game).expect("the game folder");
    fs::write(game.join("game.exe"), b"MZ").expect("the game exe");
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("data"),
    })
    .expect("the state");
    state.settings_mut().game_folder = Some(game.clone());
    state.settings_mut().game_exe = Some(game.join("game.exe"));
    state.judge().expect("the data folder")
}

fn own_build(link: &str) -> Build {
    OwnBuild::new(link, true)
        .expect("an own build entry")
        .build()
        .expect("an own build")
}

fn own_id(link: &str) -> String {
    own_build(link).id
}

fn s(build: &Build) -> Source {
    Source::of(build)
}

fn put_release(forge: &Forge, repository: &str, tag: &str, assets: &[Value]) -> Value {
    put_release_at(forge, repository, tag, DATE, assets)
}

fn put_release_at(
    forge: &Forge,
    repository: &str,
    tag: &str,
    published: &str,
    assets: &[Value],
) -> Value {
    let list = json!([{
        "id": 1,
        "tag_name": tag,
        "name": format!("a release {tag}"),
        "draft": false,
        "prerelease": false,
        "published_at": published,
        "assets": assets,
    }]);
    forge.put(&releases_path(repository), Answer::Body(list.to_string()));
    list[0].clone()
}

fn lookup(
    forge: &Forge,
    build: &Build,
    rule: Option<&FileRule>,
    system: System,
    maker: Option<CardMaker>,
) -> Result<OwnLookup, LookupError> {
    own_lookup_with(
        &forge.pace(),
        build,
        rule,
        system,
        maker,
        &Cancel::default(),
    )
}

#[test]
fn repository_links_take_every_form_and_refuse_every_near_miss() {
    let same = "https://git.gtahub.st/ClemEsBot1/Vodka-Continued";
    for form in [
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued",
        "  https://git.gtahub.st/ClemEsBot1/Vodka-Continued  ",
        "HTTPS://GIT.GTAHUB.ST/ClemEsBot1/Vodka-Continued",
        "Https://Git.Gtahub.St/ClemEsBot1/Vodka-Continued/",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued.git",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued.GIT",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued.git/",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued/releases",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued/releases/tag/v1.1.1",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued/tree/main",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued/src/main/bin",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued.Git/releases/tag/v1",
    ] {
        assert_eq!(
            own::repository_link(form).as_deref(),
            Some(same),
            "{form:?}"
        );
    }
    assert!(own::same_repository(
        same,
        "https://GIT.GTAHUB.ST/CLEMESBOT1/vodka-continued"
    ));
    for refused in [
        "http://git.gtahub.st/ClemEsBot1/Vodka-Continued",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued?tab=readme",
        "https://git.gtahub.st/ClemEsBot1/Vodka-Continued#readme",
        "https://user@git.gtahub.st/ClemEsBot1/Vodka-Continued",
        "https://git.gtahub.st:8443/ClemEsBot1/Vodka-Continued",
        "https://localhost/a/b",
        "https://192.168.1.2/a/b",
        "https://127.0.0.1/a/b",
        "https://git.gtahub.st/ClemEsBot1",
        "https://git.gtahub.st/ClemEsBot1/",
        "https://git.gtahub.st/ClemEsBot1/.git",
        "https://git.gtahub.st//Vodka",
        "https://git.gtahub.st/owner/na me",
        "https://git.gtahub.st/owner/name/releases",
        "not a link",
        "",
        "  ",
    ] {
        if refused.ends_with("/name/releases") {
            assert!(
                own::repository_link(refused).is_some(),
                "a deeper path is taken: {refused:?}"
            );
        } else {
            assert_eq!(own::repository_link(refused), None, "{refused:?}");
        }
    }
    // The official larp's links are the host, owner and name of the list's larp files.
    let folder = tempfile::tempdir().expect("a test folder");
    let updates = built_in(folder.path());
    let links = updates.with_lists(|lists| own::official_links(lists.current()));
    assert_eq!(
        links,
        [
            "https://git.larpcity.xyz/larpcity/larp",
            "https://github.com/larpcity/larp",
        ]
    );
    // The id is stable, depends on the repository alone, and has the list-forbidden form.
    assert_eq!(own_id(FORGE), own_id("https://FORGE.example/maker/larp"));
    let id = own_id(FORGE);
    assert_eq!(id.len(), 37);
    assert!(id.starts_with("larp-") && list::is_own_build_id(&id));
}

#[test]
fn a_repository_name_with_a_non_ascii_letter_is_refused_without_a_panic() {
    for link in [
        "https://example.com/owner/a€de",
        "https://example.com/owner/游戏",
        "https://example.com/owner/играx",
        "https://example.com/owner/éabc",
    ] {
        assert_eq!(own::repository_link(link), None, "{link}");
    }
    // Such an entry in a settings file is kept as written and starts nothing.
    let raw = json!([
        {"repository": "https://example.com/owner/a€de", "confirmed": true},
        {"repository": "https://example.com/owner/游戏", "confirmed": true},
    ]);
    let builds: OwnBuilds = serde_json::from_value(raw.clone()).expect("the list");
    assert_eq!(builds.iter().count(), 0);
    assert_eq!(serde_json::to_value(&builds).expect("write"), raw);
    let folder = tempfile::tempdir().expect("a test folder");
    fs::write(
        folder.path().join("settings.json"),
        json!({"sound": false, "own_builds": raw}).to_string(),
    )
    .expect("write the settings");
    let loaded = Settings::load(folder.path());
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert!(!loaded.settings.sound);
    assert_eq!(loaded.settings.own_builds.iter().count(), 0);
}

#[test]
fn an_entry_is_read_only_when_its_fields_are_sound_and_others_stay_as_written() {
    let raw = json!([
        {
            "repository": "https://forge.example/maker/larp",
            "confirmed": true,
            "file_rule": "larp",
            "program": "bin/larp.exe"
        },
        42,
        {"repository": "https://forge.example/maker/bad", "program": "../../x.exe"},
        {
            "repository": "https://forge.example/maker/future",
            "confirmed": true,
            "new_field": {"x": 1}
        },
        {"repository": "https://localhost/a/b", "confirmed": true},
        {"repository": "https://forge.example/maker/rule", "file_rule": "a\nb"},
        {"repository": "https://forge.example/maker/name", "file_rule": "Game-{tag}.zip"},
    ]);
    let builds: OwnBuilds = serde_json::from_value(raw.clone()).expect("the list");
    let read: Vec<&OwnBuild> = builds.iter().collect();
    assert_eq!(read.len(), 2, "{read:?}");
    assert_eq!(read[0].repository, "https://forge.example/maker/larp");
    assert!(read[0].confirmed);
    assert_eq!(read[0].file_rule, Some(FileRule::Larp));
    assert_eq!(read[0].program.as_deref(), Some("bin/larp.exe"));
    assert_eq!(read[1].repository, "https://forge.example/maker/name");
    assert_eq!(
        read[1].file_rule,
        Some(FileRule::Name("Game-{tag}.zip".into()))
    );
    // Every entry this version does not read is written back as it was.
    let written = serde_json::to_value(&builds).expect("serialize");
    let array = written.as_array().expect("an array");
    assert_eq!(array.len(), 7);
    for at in [1, 2, 3, 4, 5] {
        assert_eq!(array[at], raw[at], "entry {at}");
    }
    // A list of another shape stays whole as well.
    let other: OwnBuilds = serde_json::from_value(json!({"future": 1})).expect("a shape");
    assert_eq!(other.iter().count(), 0);
    assert_eq!(
        serde_json::to_value(&other).expect("write"),
        json!({"future": 1})
    );
    // The rest of the settings loads around a damaged list.
    let folder = tempfile::tempdir().expect("a test folder");
    let mut file = json!({"sound": false, "own_builds": [42, {"repository": 7}]});
    fs::create_dir_all(folder.path()).expect("the config folder");
    fs::write(folder.path().join("settings.json"), file.to_string()).expect("write");
    let loaded = Settings::load(folder.path());
    assert!(loaded.unreadable.is_none(), "{:?}", loaded.unreadable);
    assert!(!loaded.settings.sound);
    assert_eq!(loaded.settings.own_builds.iter().count(), 0);
    file["sound"] = json!(false);
    assert_eq!(
        serde_json::to_value(&loaded.settings).expect("write")["own_builds"],
        json!([42, {"repository": 7}])
    );
    // Unknown top-level fields of a newer SixStar stay.
    let newer: Settings = serde_json::from_value(json!({
        "version": 1,
        "sound": false,
        "future": 1,
    }))
    .expect("a newer file");
    assert_eq!(
        serde_json::to_value(&newer).expect("write")["future"],
        json!(1)
    );
}

#[test]
fn two_windows_changes_join_entry_by_entry() {
    let mut read = OwnBuilds::default();
    read.add("https://forge.example/maker/one", false);
    read.add("https://forge.example/maker/two", true);
    // Window A adds three and confirms one; window B removes two.
    let mut mine = read.clone();
    mine.add("https://forge.example/maker/three", true);
    assert!(mine.confirm("https://forge.example/maker/one"));
    let mut file = read.clone();
    assert!(
        file.remove(&own_id("https://forge.example/maker/two"))
            .is_some()
    );
    let joined = OwnBuilds::on_top_of(mine, &read, file);
    let repositories: Vec<&str> = joined.iter().map(|e| e.repository.as_str()).collect();
    assert_eq!(
        repositories,
        [
            "https://forge.example/maker/one",
            "https://forge.example/maker/three",
        ]
    );
    assert!(
        joined
            .find_repository("https://forge.example/maker/one")
            .is_some_and(|e| e.confirmed)
    );
}

#[test]
fn a_release_lists_its_archives_and_takes_the_rule_that_fits() {
    let larp_files = [
        "larp-v1.3.1-linux-linux-FULL.zip",
        "larp-v1.3.1-windows-FULL.zip",
        "larp-v1.3.1-amd-windows-amd-FULL.zip",
        "larp-v1.3.1-arc-windows-arc-FULL.zip",
        "larp-v1.3.1-linux-linux-UPDATE.zip",
        "larp-v1.3.1-windows-UPDATE.zip",
        "larp-v1.3.1-macos-FULL.zip",
        "SHA256SUMS.txt",
    ];
    let assets: Vec<Value> = larp_files.iter().map(|name| unserved(name, 9)).collect();
    let forge = Forge::start();
    put_release(&forge, FORGE, "v1.3.1", &assets);
    let build = own_build(FORGE);
    // larp's own file rule for this system and card, which each card takes without asking.
    let linux = lookup(&forge, &build, None, System::Linux, None).expect("Linux");
    assert_eq!(
        linux.chosen.as_ref().map(|c| c.release().asset.as_str()),
        Some("larp-v1.3.1-linux-linux-FULL.zip")
    );
    assert_eq!(linux.store_rule, Some(FileRule::Larp));
    for (maker, file) in [
        (CardMaker::Nvidia, "larp-v1.3.1-windows-FULL.zip"),
        (CardMaker::Amd, "larp-v1.3.1-amd-windows-amd-FULL.zip"),
        (CardMaker::Intel, "larp-v1.3.1-arc-windows-arc-FULL.zip"),
    ] {
        let found = lookup(&forge, &build, None, System::Windows, Some(maker)).expect("Windows");
        assert_eq!(
            found.chosen.as_ref().map(|c| c.release().asset.as_str()),
            Some(file),
            "{maker:?}"
        );
        assert_eq!(found.store_rule, Some(FileRule::Larp), "{maker:?}");
    }
    // No card known: the archives that fit the system, UPDATE zips and other systems left out.
    let unknown = lookup(&forge, &build, None, System::Windows, None).expect("unknown card");
    assert!(unknown.chosen.is_none());
    let rows: Vec<&str> = unknown.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        rows,
        [
            "larp-v1.3.1-windows-FULL.zip",
            "larp-v1.3.1-amd-windows-amd-FULL.zip",
            "larp-v1.3.1-arc-windows-arc-FULL.zip",
        ]
    );
    // A stored rule asks with the version's question when it fits nothing.
    let asked =
        lookup(&forge, &build, Some(&FileRule::Larp), System::Linux, None).expect("the rule");
    assert!(asked.chosen.is_some());
    assert!(asked.had_rule);

    // larp-rtx v0.4.2 has its FULL and UPDATE zips; the UPDATE is no archive.
    let forge = Forge::start();
    let rtx = own_build("https://github.com/cixxwastaken/larp-rtx");
    put_release(
        &forge,
        &rtx.repository,
        "v0.4.2",
        &[
            unserved("larp-rtx-v0.4.2-windows-FULL.zip", 100),
            unserved("larp-rtx-v0.4.2-windows-UPDATE.zip", 10),
            unserved("SHA256SUMS.txt", 50),
        ],
    );
    let held = lookup(&forge, &rtx, None, System::Linux, None).expect("rtx");
    assert_eq!(
        held.chosen.as_ref().map(|c| c.release().asset.as_str()),
        Some("larp-rtx-v0.4.2-windows-FULL.zip")
    );
    assert_eq!(
        held.store_rule,
        Some(FileRule::Name("larp-rtx-{tag}-windows-FULL.zip".into()))
    );
    // v0.5.0 renamed its file: the rule fits nothing and the release's archives are the rows.
    put_release(
        &forge,
        &rtx.repository,
        "v0.5.0",
        &[unserved("larp-rtx-win64.zip", 100)],
    );
    let renamed = lookup(&forge, &rtx, held.store_rule.as_ref(), System::Linux, None)
        .expect("the renamed release");
    assert!(renamed.chosen.is_none());
    assert!(renamed.had_rule);
    assert_eq!(renamed.version, "v0.5.0");
    assert_eq!(renamed.rows.len(), 1);
    assert_eq!(renamed.rows[0].name, "larp-rtx-win64.zip");

    // vodka-continued 1.1.1: the linux tar.gz is no archive here; the zip is the one.
    let vodka = own_build("https://git.gtahub.st/ClemEsBot1/vodka-continued");
    let forge = Forge::start();
    put_release(
        &forge,
        &vodka.repository,
        "1.1.1",
        &[
            unserved("SHA256SUMS.txt", 196),
            unserved("vodka-continued-linux-x86_64.tar.gz", 28_968_970),
            unserved("vodka-continued-win64.zip", 26_991_184),
        ],
    );
    let found = lookup(&forge, &vodka, None, System::Linux, None).expect("vodka");
    assert_eq!(
        found.chosen.as_ref().map(|c| c.release().asset.as_str()),
        Some("vodka-continued-win64.zip")
    );
    assert_eq!(
        found.store_rule,
        Some(FileRule::Name("vodka-continued-win64.zip".into()))
    );
    // The next release with the same name fits the literal rule again.
    put_release(
        &forge,
        &vodka.repository,
        "1.1.2",
        &[unserved("vodka-continued-win64.zip", 26_991_185)],
    );
    let next = lookup(
        &forge,
        &vodka,
        found.store_rule.as_ref(),
        System::Linux,
        None,
    )
    .expect("the next release");
    assert_eq!(
        next.chosen.as_ref().map(|c| c.release().asset.as_str()),
        Some("vodka-continued-win64.zip")
    );

    // GimzzyLarp v4.5.2 -> the tag inside the name, case ignored, then V5-1 and V5.2.
    let gimzzy = own_build("https://git.gtahub.st/gimzzy/GimzzyLarp");
    let forge = Forge::start();
    put_release(
        &forge,
        &gimzzy.repository,
        "v4.5.2",
        &[unserved("GimzzyLarpV4.5.2.zip", 10)],
    );
    let found = lookup(&forge, &gimzzy, None, System::Windows, None).expect("4.5.2");
    assert_eq!(
        found.store_rule,
        Some(FileRule::Name("GimzzyLarp{tag}.zip".into()))
    );
    put_release(
        &forge,
        &gimzzy.repository,
        "V5-1",
        &[unserved("GimzzyLarpV5-1.zip", 10)],
    );
    let found = lookup(
        &forge,
        &gimzzy,
        found.store_rule.as_ref(),
        System::Windows,
        None,
    )
    .expect("V5-1");
    assert_eq!(
        found.chosen.as_ref().map(|c| c.release().asset.as_str()),
        Some("GimzzyLarpV5-1.zip")
    );
    assert_eq!(found.store_rule, None);
    put_release(
        &forge,
        &gimzzy.repository,
        "V5.2",
        &[unserved("GimzzyLarpV5.zip", 10)],
    );
    let next_rule = found.rows[0].rule.clone();
    let found = lookup(&forge, &gimzzy, Some(&next_rule), System::Windows, None).expect("V5.2");
    assert!(found.chosen.is_none());
    assert!(found.had_rule);
    assert_eq!(found.rows[0].name, "GimzzyLarpV5.zip");
    // Two archives that both fit the tag rule: nothing is guessed and both are rows.
    let tag_rule = FileRule::Name("GimzzyLarp{tag}.zip".into());
    put_release(
        &forge,
        &gimzzy.repository,
        "V5.3",
        &[
            unserved("GimzzyLarpV5.3.zip", 10),
            unserved("GimzzyLarp5.3.zip", 11),
        ],
    );
    let two = lookup(&forge, &gimzzy, Some(&tag_rule), System::Windows, None).expect("two fit");
    assert!(two.chosen.is_none());
    assert!(two.had_rule);
    assert_eq!(two.rows.len(), 2);
    assert_eq!(two.rows[0].name, "GimzzyLarpV5.3.zip");
    assert_eq!(two.rows[1].name, "GimzzyLarp5.3.zip");

    // victory-bogdy v2.5.0: four numbered parts are one archive with all their bytes.
    let victory = own_build("https://git.gtahub.st/ByBogdy/victory-bogdy");
    let forge = Forge::start();
    let parts: Vec<Value> = (1..=4_u64)
        .map(|n| {
            unserved(
                &format!("victory-bogdy-v2.5.0-windows-x64-x86-64-v3.zip.{n:03}"),
                1000 + n,
            )
        })
        .collect();
    let mut assets = parts;
    assets.push(json!({
        "id": 7,
        "name": "victory-amd.exe",
        "size": 5000,
        "browser_download_url": "https://files.example/victory-amd.exe",
    }));
    assets.push(unserved("SHA256SUMS.txt", 120));
    put_release(&forge, &victory.repository, "v2.5.0", &assets);
    let found = lookup(
        &forge,
        &victory,
        None,
        System::Windows,
        Some(CardMaker::Nvidia),
    )
    .expect("victory");
    assert_eq!(found.rows.len(), 1);
    assert_eq!(
        found.rows[0].name,
        "victory-bogdy-v2.5.0-windows-x64-x86-64-v3.zip"
    );
    assert_eq!(found.rows[0].size, 1001 + 1002 + 1003 + 1004);
    assert_eq!(
        found.store_rule,
        Some(FileRule::Name(
            "victory-bogdy-{tag}-windows-x64-x86-64-v3.zip".into()
        ))
    );
    // A numbered set with a gap is no archive.
    let forge = Forge::start();
    put_release(
        &forge,
        &victory.repository,
        "v2.5.1",
        &[
            unserved("victory-bogdy-2.5.1.zip.001", 10),
            unserved("victory-bogdy-2.5.1.zip.003", 10),
        ],
    );
    let error = lookup(&forge, &victory, None, System::Windows, None).expect_err("a gap");
    assert!(matches!(error, LookupError::NoArchive { .. }), "{error:?}");
    // A lone part is no archive either, and the base beside parts is its own archive.
    let forge = Forge::start();
    put_release(
        &forge,
        &victory.repository,
        "v2.5.2",
        &[unserved("victory-bogdy-2.5.2.zip.001", 10)],
    );
    assert!(matches!(
        lookup(&forge, &victory, None, System::Windows, None).expect_err("a lone part"),
        LookupError::NoArchive { .. }
    ));
    put_release(
        &forge,
        &victory.repository,
        "v2.5.3",
        &[
            unserved("v-bogdy-2.5.3.zip", 10),
            unserved("v-bogdy-2.5.3.zip.001", 4),
            unserved("v-bogdy-2.5.3.zip.002", 4),
        ],
    );
    let beside = lookup(&forge, &victory, None, System::Windows, None).expect("beside");
    assert_eq!(beside.rows.len(), 1);
    assert_eq!(beside.rows[0].name, "v-bogdy-2.5.3.zip");
    assert_eq!(beside.rows[0].size, 10);

    // launcher-v2.0.0 has no archive.
    let forge = Forge::start();
    put_release(
        &forge,
        &victory.repository,
        "launcher-v2.0.0",
        &[
            json!({
                "id": 7,
                "name": "VIctory-Bogdy-Launcher.exe",
                "size": 15_644_160,
                "browser_download_url": "https://files.example/VIctory-Bogdy-Launcher.exe",
            }),
            unserved("SHA256.txt", 93),
        ],
    );
    assert!(matches!(
        lookup(&forge, &victory, None, System::Windows, None).expect_err("no archive"),
        LookupError::NoArchive { .. }
    ));
}

#[test]
fn a_rule_names_a_file_and_writing_its_tag_matches_the_next_release() {
    assert_eq!(
        rule_for("GimzzyLarpV4.5.2.zip", "v4.5.2"),
        FileRule::Name("GimzzyLarp{tag}.zip".into())
    );
    assert_eq!(
        rule_for("GimzzyLarpV5-1.zip", "V5-1"),
        FileRule::Name("GimzzyLarp{tag}.zip".into())
    );
    assert_eq!(
        rule_for("GimzzyLarpV4.5.3.zip", "v4.5.2"),
        FileRule::Name("GimzzyLarpV4.5.3.zip".into())
    );
    assert_eq!(
        rule_for("game-1.0.zip", "v1.0"),
        FileRule::Name("game-{tag}.zip".into())
    );
    assert_eq!(
        rule_for("game-v1.0.zip", "v1.0"),
        FileRule::Name("game-{tag}.zip".into())
    );
    assert_eq!(
        rule_for("vodka-continued-win64.zip", "1.1.1"),
        FileRule::Name("vodka-continued-win64.zip".into())
    );
    let tag_rule = FileRule::Name("GimzzyLarp{tag}.zip".into());
    assert!(fits(&tag_rule, "GimzzyLarpV4.5.3.zip", "v4.5.3"));
    assert!(fits(&tag_rule, "GimzzyLarpv4.5.3.zip", "v4.5.3"));
    assert!(fits(&tag_rule, "gimzzylarpV4.5.3.ZIP", "v4.5.3"));
    assert!(!fits(&tag_rule, "GimzzyLarpV4.5.3.zip", "v4.5.4"));
    let short = FileRule::Name("game-{tag}.zip".into());
    assert!(fits(&short, "game-v1.1.zip", "v1.1"));
    assert!(fits(&short, "game-1.1.zip", "v1.1"));
    assert!(fits(&short, "Game-1.1.zip", "1.1"));
    let literal = FileRule::Name("vodka-continued-win64.zip".into());
    assert!(fits(&literal, "VODKA-CONTINUED-WIN64.ZIP", "1.1.2"));
    assert!(!fits(&literal, "vodka-continued-win64-2.zip", "1.1.2"));
    assert!(!fits(
        &FileRule::Larp,
        "larp-v1.3.1-linux-linux-FULL.zip",
        "v1.3.1"
    ));
}

#[test]
fn a_rule_with_braces_or_a_long_name_is_stored_and_read_again() {
    // A name holding braces and the tag: the tag becomes the mark and the braces are escaped so
    // the stored rule reads back and matches the next release.
    let rule = rule_for("Larp-{nightly}-v1.zip", "v1");
    assert_eq!(rule, FileRule::Name("Larp-{{nightly}}-{tag}.zip".into()));
    assert!(fits(&rule, "Larp-{nightly}-v2.zip", "v2"));
    assert!(!fits(&rule, "Larp-nightly-v2.zip", "v2"));
    let entry = OwnBuild {
        repository: FORGE.to_owned(),
        confirmed: true,
        file_rule: Some(rule),
        program: Some("bin/larp.exe".into()),
    };
    let written = serde_json::to_value(&entry).expect("write");
    let read: OwnBuild = serde_json::from_value(written).expect("read back");
    assert_eq!(read, entry);
    // A literal name holding the mark itself does not become the mark.
    let literal = rule_for("a-{tag}-b.zip", "zzz");
    assert_eq!(literal, FileRule::Name("a-{{tag}}-b.zip".into()));
    assert!(fits(&literal, "a-{tag}-b.zip", "zzz"));
    assert!(!fits(&literal, "a-zzz-b.zip", "zzz"));
    // A name whose rule grows past 255 bytes with the mark is still stored and read again.
    let name = format!("{}-v1.zip", "a".repeat(248));
    assert_eq!(name.len(), 255);
    let grown = rule_for(&name, "v1");
    assert_ne!(grown, FileRule::Name(name));
    let entry = OwnBuild {
        repository: FORGE.to_owned(),
        confirmed: true,
        file_rule: Some(grown.clone()),
        program: Some("bin/larp.exe".into()),
    };
    let written = serde_json::to_value(&entry).expect("write");
    let read: OwnBuild = serde_json::from_value(written).expect("read back");
    assert_eq!(read, entry);
    let next = format!("{}-v2.zip", "a".repeat(248));
    assert!(fits(&grown, &next, "v2"));
}

#[test]
fn the_picked_program_waits_across_a_restart_and_starts() {
    let data = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(data.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build(FORGE);
    let two = zip_of(&[("tool.exe", b"MZ tool"), ("game.exe", b"MZ game")]);
    put_release(
        &forge,
        &build.repository,
        "v1",
        &[served(&forge, "fast.zip", &two)],
    );
    let found = lookup(&forge, &build, None, System::Linux, None).expect("lookup");
    let choice = found.chosen.expect("the one archive");
    let done = install_own_with(
        &forge.conduct(),
        &path,
        &build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the install");
    let programs = match done {
        OwnInstall::ChooseProgram { programs } => programs,
        OwnInstall::Installed(other) => panic!("expected a program pick, got {other:?}"),
    };
    assert_eq!(programs, ["tool.exe", "game.exe"]);
    // Until the pick is made a first install is not installed, and the pending version lies there.
    assert_eq!(installed(&path, &build), None);
    assert_eq!(pending_programs(&path, &build), Some(programs));
    assert!(download_started(&path, &build));
    // Picking a program not found is refused; picking one found installs it without a download.
    assert!(matches!(
        pick_own_program_in(&path, &build, "other.exe"),
        Err(InstallError::Source { .. })
    ));
    let picked = pick_own_program_in(&path, &build, "game.exe").expect("the pick");
    assert_eq!(picked.executable, Path::new("game.exe"));
    assert_eq!(picked.version, "v1");
    assert_eq!(pending_programs(&path, &build), None);
    assert_eq!(installed(&path, &build), Some(picked));
    // The record holds the chosen program and file, the source keeps larp's fields.
    let folder = path
        .join("tools")
        .join(folder_name(&build, s(&build).key()).expect("a folder"));
    let record: Value =
        serde_json::from_slice(&fs::read(folder.join(".installed.json")).expect("the record"))
            .expect("json");
    assert_eq!(record["source"]["id"], "larp");
    assert_eq!(record["source"]["executable"], "bin/larp.exe");
    assert_eq!(record["program"], "game.exe");
    assert_eq!(record["file"], "fast.zip");
    // The next version with the same program asks nothing.
    let picked = own::build_of(&build.repository, Some("game.exe")).expect("the build");
    let next = zip_of(&[("game.exe", b"MZ game 2"), ("tool.exe", b"MZ tool")]);
    put_release(
        &forge,
        &picked.repository,
        "v2",
        &[served(&forge, "fast.zip", &next)],
    );
    let found = lookup(&forge, &picked, None, System::Linux, None).expect("lookup v2");
    let choice = found.chosen.expect("the one archive");
    match install_own_with(
        &forge.conduct(),
        &path,
        &picked,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("v2")
    {
        OwnInstall::Installed(now) => assert_eq!(now.version, "v2"),
        OwnInstall::ChooseProgram { programs } => {
            panic!("expected an install, got {programs:?}")
        }
    }
    // The next version without that program asks again, and the installed version keeps playing.
    let renamed = zip_of(&[("alpha.exe", b"MZ a"), ("beta.exe", b"MZ b")]);
    put_release(
        &forge,
        &picked.repository,
        "v3",
        &[served(&forge, "fast.zip", &renamed)],
    );
    let found = lookup(&forge, &picked, None, System::Linux, None).expect("lookup v3");
    let choice = found.chosen.expect("the one archive");
    match install_own_with(
        &forge.conduct(),
        &path,
        &picked,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("v3")
    {
        OwnInstall::ChooseProgram { programs } => assert_eq!(programs, ["alpha.exe", "beta.exe"]),
        OwnInstall::Installed(now) => panic!("expected a pick, got {now:?}"),
    }
    let still = installed(&path, &picked).expect("v2 stays installed");
    assert_eq!(still.version, "v2");
    // An archive without a program leaves nothing on a first install and the version in use on
    // an update.
    let none = zip_of(&[("readme.txt", b"nothing")]);
    put_release(
        &forge,
        &build.repository,
        "v1",
        &[served(&forge, "fast.zip", &none)],
    );
    let fresh = own::build_of(&build.repository, Some("game.exe")).expect("the build");
    let other_data = tempfile::tempdir().expect("a second folder");
    let fresh_folder = claimed(other_data.path());
    let fresh_path = fresh_folder.path().to_owned();
    let found = lookup(&forge, &fresh, None, System::Linux, None).expect("lookup");
    let choice = found.chosen.expect("the one archive");
    let refused = install_own_with(
        &forge.conduct(),
        &fresh_path,
        &fresh,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect_err("no program");
    assert!(
        matches!(&refused, InstallError::NoProgram { file, .. } if file == "fast.zip"),
        "{refused:?}"
    );
    assert_eq!(installed(&fresh_path, &fresh), None);
    let folder = fresh_path
        .join("tools")
        .join(folder_name(&fresh, s(&fresh).key()).expect("a folder"));
    assert!(
        !folder.join("v1").exists(),
        "no version stays on a first install"
    );
    assert!(
        !folder.exists(),
        "the maker folder and lock go with the failed first install"
    );
    put_release(
        &forge,
        &picked.repository,
        "v3",
        &[served(&forge, "fast.zip", &none)],
    );
    let found = lookup(&forge, &picked, None, System::Linux, None).expect("lookup");
    let choice = found.chosen.expect("the one archive");
    assert!(matches!(
        install_own_with(
            &forge.conduct(),
            &path,
            &picked,
            &choice,
            &Cancel::default(),
            &mut |_| {}
        ),
        Err(InstallError::NoProgram { .. })
    ));
    assert_eq!(
        installed(&path, &picked).map(|i| i.version),
        Some("v2".to_owned())
    );
    // bin/larp.exe is taken without asking, in a wrapper folder too.
    let wrapped = zip_of(&[
        ("Fast/bin/larp.exe", b"MZ larp"),
        ("Fast/tool.exe", b"MZ tool"),
    ]);
    let wrap_build = own_build("https://forge.example/maker/wrapped");
    put_release(
        &forge,
        &wrap_build.repository,
        "v1",
        &[served(&forge, "wrap.zip", &wrapped)],
    );
    let found = lookup(&forge, &wrap_build, None, System::Linux, None).expect("lookup");
    let choice = found.chosen.expect("the one archive");
    match install_own_with(
        &forge.conduct(),
        &fresh_path,
        &wrap_build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("wrapped")
    {
        OwnInstall::Installed(now) => {
            assert_eq!(now.executable, Path::new("bin/larp.exe"));
            assert_eq!(now.root.file_name(), Some(std::ffi::OsStr::new("Fast")));
        }
        OwnInstall::ChooseProgram { programs } => {
            panic!("expected an install, got {programs:?}")
        }
    }
}

#[test]
fn every_file_address_is_checked_and_nothing_is_downloaded() {
    for address in [
        "http://files.example/larp.zip",
        "https://localhost/larp.zip",
        "https://127.0.0.1/larp.zip",
        "https://10.0.0.5/larp.zip",
        "https://192.168.1.1/larp.zip",
        "file:///etc/passwd/larp.zip",
        "ftp://files.example/larp.zip",
    ] {
        let forge = Forge::start();
        let build = own_build(FORGE);
        let mut asset = unserved("larp-v1.3.1-linux-linux-FULL.zip", 9);
        asset["browser_download_url"] = json!(address);
        put_release(&forge, &build.repository, "v1.3.1", &[asset]);
        let error = lookup(&forge, &build, None, System::Linux, None).expect_err(address);
        assert!(
            matches!(error, LookupError::Unreadable { refused: true, .. }),
            "{address}: {error:?}"
        );
        assert_eq!(forge.asked(), [releases_path(FORGE)], "{address}");
    }
    // The same check holds whatever program the entry names.
    let tool = own::build_of(FORGE, Some("tool.exe")).expect("a build with another program");
    let forge = Forge::start();
    let mut asset = unserved("larp-v1.3.1-linux-linux-FULL.zip", 9);
    asset["browser_download_url"] = json!("http://files.example/larp.zip");
    put_release(&forge, &tool.repository, "v1.3.1", &[asset]);
    assert!(matches!(
        lookup(&forge, &tool, None, System::Linux, None).expect_err("plain http"),
        LookupError::Unreadable { refused: true, .. }
    ));
    // The sums list's own address is checked too.
    let forge = Forge::start();
    let build = own_build(FORGE);
    let mut sums = unserved("SHA256SUMS.txt", 10);
    sums["browser_download_url"] = json!("http://files.example/SHA256SUMS.txt");
    put_release(
        &forge,
        &build.repository,
        "v1.3.1",
        &[unserved("larp-v1.3.1-linux-linux-FULL.zip", 9), sums],
    );
    assert!(matches!(
        lookup(&forge, &build, None, System::Linux, None).expect_err("sums address"),
        LookupError::Unreadable { refused: true, .. }
    ));
    // A download sent on to a plain-http or a private address is refused before that address is
    // asked.
    for target in [
        "http://127.0.0.1:9/larp.zip",
        "https://192.168.1.2/larp.zip",
        "file:///etc/passwd/larp.zip",
    ] {
        let forge = Forge::start();
        let build = own_build(FORGE);
        let zip = zip_of(&[("bin/larp.exe", b"MZ larp")]);
        let mut asset = served(&forge, "larp-v1.3.1-linux-linux-FULL.zip", &zip);
        asset["browser_download_url"] = json!(forge.address("/redirect"));
        forge.put("/redirect", Answer::Redirect(target.to_owned()));
        put_release(&forge, &build.repository, "v1.3.1", &[asset]);
        let found = lookup(&forge, &build, None, System::Linux, None).expect("lookup");
        let choice = found.chosen.expect("the archive");
        let data = tempfile::tempdir().expect("a test folder");
        let data_folder = claimed(data.path());
        let error = install_own_with(
            &forge.conduct(),
            data_folder.path(),
            &build,
            &choice,
            &Cancel::default(),
            &mut |_| {},
        )
        .expect_err("a redirect to another address");
        assert!(
            matches!(&error, InstallError::Fetch { source, .. } if matches!(**source, FetchError::NotHttps { .. })),
            "{target}: {error:?}"
        );
        assert!(!forge.asked().contains(&"/larp.zip".to_owned()), "{target}");
        assert!(
            !forge.asked().iter().any(|path| path.contains("192.168")),
            "{target}: {:?}",
            forge.asked()
        );
    }
    // A release list sent on to another address is refused too.
    let forge = Forge::start();
    forge.put(
        &releases_path(FORGE),
        Answer::Redirect("https://elsewhere.example/releases".to_owned()),
    );
    let error = lookup(&forge, &build, None, System::Linux, None).expect_err("a redirect");
    assert!(
        matches!(error, LookupError::Status { status: 302, .. }),
        "{error:?}"
    );
}

#[test]
fn a_numbered_set_of_parts_installs_whole() {
    let data = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(data.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build("https://forge.example/maker/victory");
    let archive = zip_of(&[("bin/larp.exe", b"MZ larp")]);
    let cuts = [
        0,
        archive.len() / 4,
        archive.len() / 2,
        3 * archive.len() / 4,
    ];
    let mut assets = Vec::new();
    for (index, window) in cuts.windows(2).enumerate() {
        let end = if index + 1 == cuts.len() - 1 {
            archive.len()
        } else {
            window[1]
        };
        let name = format!("victory.zip.{:03}", index + 1);
        assets.push(served(&forge, &name, &archive[window[0]..end]));
    }
    put_release(&forge, &build.repository, "v2.5.0", &assets);
    let found = lookup(&forge, &build, None, System::Linux, None).expect("lookup");
    assert_eq!(found.rows.len(), 1);
    assert_eq!(found.rows[0].name, "victory.zip");
    assert_eq!(found.rows[0].size, archive.len() as u64);
    let choice = found.chosen.expect("the one archive");
    let done = install_own_with(
        &forge.conduct(),
        &path,
        &build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the parts install as one archive");
    let installed = match done {
        OwnInstall::Installed(installed) => installed,
        OwnInstall::ChooseProgram { programs } => panic!("expected an install, got {programs:?}"),
    };
    assert_eq!(installed.version, "v2.5.0");
    assert_eq!(installed.executable, Path::new("bin/larp.exe"));
    assert_eq!(
        fs::read(installed.root.join("bin/larp.exe")).expect("the program"),
        b"MZ larp"
    );
}

#[test]
fn a_numbered_set_replaced_under_its_tag_at_the_same_size_is_an_offer() {
    let data = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(data.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build("https://forge.example/maker/victory");
    let archive = zip_of(&[("bin/larp.exe", b"MZ larp")]);
    let cut = archive.len() / 2;
    let parts = |forge: &Forge| -> Vec<Value> {
        [&archive[..cut], &archive[cut..]]
            .into_iter()
            .enumerate()
            .map(|(index, chunk)| served(forge, &format!("victory.zip.{:03}", index + 1), chunk))
            .collect()
    };
    put_release(&forge, &build.repository, "v2.5.0", &parts(&forge));
    let found = lookup(&forge, &build, None, System::Linux, None).expect("lookup");
    let choice = found.chosen.expect("the one archive");
    let installed = match install_own_with(
        &forge.conduct(),
        &path,
        &build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install")
    {
        OwnInstall::Installed(installed) => installed,
        OwnInstall::ChooseProgram { programs } => panic!("expected an install, got {programs:?}"),
    };
    assert_eq!(own_offer(&path, &build, &choice, Some(&installed)), None);
    // The maker replaces one part with other bytes under the same tag and total size.
    let mut replaced = parts(&forge);
    replaced[0]["id"] = json!(8);
    put_release(&forge, &build.repository, "v2.5.0", &replaced);
    let found = lookup(&forge, &build, None, System::Linux, None).expect("lookup");
    let later = found.chosen.expect("the one archive");
    assert_eq!(later.release().size, archive.len() as u64);
    let offer = own_offer(&path, &build, &later, Some(&installed)).expect("an offer");
    assert!(offer.changed);
}

#[test]
fn one_function_answers_which_build_a_start_uses() {
    let folder = tempfile::tempdir().expect("a test folder");
    let updates = built_in(&folder.path().join("config"));
    let data = tempfile::tempdir().expect("a data folder");
    let data_folder = claimed(data.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build(FORGE);
    let zip = zip_of(&[("bin/larp.exe", b"MZ larp")]);
    put_release(
        &forge,
        &build.repository,
        "v1",
        &[served(&forge, "larp-v1.0.0-linux-linux-FULL.zip", &zip)],
    );
    let found = lookup(&forge, &build, Some(&FileRule::Larp), System::Linux, None).expect("lookup");
    let choice = found.chosen.expect("the archive");
    install_own_with(
        &forge.conduct(),
        &path,
        &build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install");
    let id = build.id.clone();
    let mut settings = Settings::default();
    assert!(settings.own_builds.add(FORGE, true).is_some());
    settings.own_builds.set_rule(&id, FileRule::Larp);
    settings.own_builds.set_program(&id, "bin/larp.exe");
    settings.build = Some(id.clone());
    let card = None;
    // The played own build starts with its yes, whole files and its program.
    let files = start_files(&updates, card, &settings, &path).expect("the own build starts");
    let started = files.build.as_ref().expect("the own build's files");
    assert_eq!(started.id, id);
    assert_eq!(started.executable, Path::new("bin/larp.exe"));
    assert_eq!(
        larp_in_use(&settings, &path).map(|(b, i)| (b.id, i.version)),
        Some((id.clone(), "v1".to_owned()))
    );
    // Its saves id and cache key are the link's of 0.1.0.
    let larp_source = Source::of(&larp_build(FORGE).expect("the old link's build")).key();
    assert_eq!(s(&build).key(), larp_source);
    assert_eq!(saves_build_id(&settings, &path), Some(id.clone()));
    assert_eq!(installed_saves_id(started), id);
    assert_eq!(id, repository_larp_id(larp_source));
    // Without its yes: nothing starts and the build is named.
    let mut unconfirmed = settings.clone();
    unconfirmed.own_builds = OwnBuilds::default();
    unconfirmed.own_builds.add(FORGE, false);
    unconfirmed.own_builds.set_program(&id, "bin/larp.exe");
    let error = start_files(&updates, card, &unconfirmed, &path).expect_err("no yes");
    let sentence = error.to_string();
    assert!(
        sentence.contains("larp (forge.example/maker) isn't confirmed yet. Confirm it on Builds."),
        "{sentence}"
    );
    // Without its program: nothing starts and the build is named.
    let mut no_program = settings.clone();
    no_program.own_builds = OwnBuilds::default();
    no_program.own_builds.add(FORGE, true);
    let error = start_files(&updates, card, &no_program, &path).expect_err("no program");
    assert!(
        error.to_string().contains("larp (forge.example/maker)"),
        "{error}"
    );
    assert!(error.to_string().contains("not installed"), "{error}");
    // With a missing file: files missing, named.
    let slot = path
        .join("tools")
        .join(folder_name(&build, s(&build).key()).expect("a folder"))
        .join("v1")
        .join("files")
        .join("bin")
        .join("larp.exe");
    fs::remove_file(&slot).expect("remove the program");
    let error = start_files(&updates, card, &settings, &path).expect_err("a missing file");
    assert!(
        error.to_string().contains("larp (forge.example/maker)"),
        "{error}"
    );
    assert!(error.to_string().contains("missing or changed"), "{error}");
    // A chosen listed build is not an own one: larp_in_use names none.
    let mut listed = settings.clone();
    listed.build = Some("fast".to_owned());
    assert_eq!(larp_in_use(&listed, &path), None);
}

#[test]
fn the_old_link_migrates_to_an_own_build_in_every_start() {
    let folder = tempfile::tempdir().expect("a test folder");
    let config = folder.path().join("config");
    fs::create_dir_all(&config).expect("the config folder");
    let build = larp_build(FORGE).expect("the old link's build");
    let source = Source::of(&build);
    #[cfg(target_os = "linux")]
    let id = repository_larp_id(source.key());
    let old = json!({
        "version": 1,
        "sound": false,
        "sources": {"larp_repository": FORGE},
        "confirmed_larp": source,
    });
    fs::write(config.join("settings.json"), old.to_string()).expect("write");
    let folders = |data: &Path| Folders {
        config: config.clone(),
        data: data.to_owned(),
    };
    // Every start that reads the settings converts the link in memory: the window, --play,
    // print-start and bench all open through State::open.
    let state = State::open(folders(&folder.path().join("data"))).expect("open");
    let settings = state.settings();
    let entry = settings
        .own_builds
        .find_repository(FORGE)
        .expect("the own build");
    #[cfg(target_os = "linux")]
    {
        assert!(entry.confirmed);
        assert_eq!(settings.build.as_deref(), Some(id.as_str()));
    }
    #[cfg(windows)]
    {
        assert!(!entry.confirmed, "the old yes does not count on Windows");
        assert_eq!(settings.build, None, "the old link was not the played one");
    }
    assert_eq!(entry.file_rule, Some(FileRule::Larp));
    assert_eq!(entry.program.as_deref(), Some("bin/larp.exe"));
    assert!(!settings.sound);
    // Opening writes nothing; the window's next save leaves the old fields out.
    let on_disk: Value =
        serde_json::from_slice(&fs::read(config.join("settings.json")).expect("read"))
            .expect("json");
    assert_eq!(on_disk["sources"]["larp_repository"], json!(FORGE));
    let saved = settings.clone();
    drop(state);
    saved.save(&config).expect("save");
    let written: Value =
        serde_json::from_slice(&fs::read(config.join("settings.json")).expect("read"))
            .expect("json");
    assert!(written.get("confirmed_larp").is_none(), "{written}");
    assert!(
        written["sources"].get("larp_repository").is_none(),
        "{written}"
    );
    assert_eq!(written["own_builds"][0]["repository"], json!(FORGE));
    assert_eq!(written["own_builds"][0]["file_rule"], json!("larp"));
    #[cfg(target_os = "linux")]
    assert_eq!(written["build"], json!(id));
    #[cfg(windows)]
    assert!(written.get("build").is_none(), "{written}");

    // Without the yes the entry is not confirmed; a listed build chosen stays chosen; a link
    // 0.1.0 skipped is dropped.
    for (old, wants) in [
        (
            json!({"version": 1, "sources": {"larp_repository": FORGE}}),
            "unconfirmed",
        ),
        (
            json!({"version": 1, "build": "fast", "sources": {"larp_repository": FORGE}, "confirmed_larp": source}),
            "listed stays",
        ),
        (
            json!({"version": 1, "sources": {"larp_repository": "https://forge.example/maker/larp/releases"}}),
            "skipped dropped",
        ),
        (
            json!({"version": 1, "sources": {"larp_repository": "https://localhost/a/b"}}),
            "local dropped",
        ),
        (json!({"version": 1, "confirmed_larp": source}), "no link"),
    ] {
        fs::write(config.join("settings.json"), old.to_string()).expect("write");
        let state = State::open(folders(&folder.path().join("data"))).expect("open");
        let settings = state.settings();
        match wants {
            "unconfirmed" => {
                let entry = settings
                    .own_builds
                    .find_repository(FORGE)
                    .expect("the own build");
                assert!(!entry.confirmed);
                #[cfg(target_os = "linux")]
                assert_eq!(settings.build.as_deref(), Some(id.as_str()));
                #[cfg(windows)]
                assert_eq!(settings.build, None);
            }
            "listed stays" => {
                assert!(settings.own_builds.find_repository(FORGE).is_some());
                assert_eq!(settings.build.as_deref(), Some("fast"));
            }
            "skipped dropped" | "local dropped" | "no link" => {
                assert!(settings.own_builds.is_empty(), "{wants}");
                assert_eq!(settings.build, None, "{wants}");
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn the_installed_files_keep_the_links_folder_and_record() {
    let data = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(data.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build(FORGE);
    let zip = zip_of(&[("bin/larp.exe", b"MZ larp")]);
    put_release(
        &forge,
        &build.repository,
        "v1",
        &[served(&forge, "larp-v1.0.0-linux-linux-FULL.zip", &zip)],
    );
    let found = lookup(&forge, &build, Some(&FileRule::Larp), System::Linux, None).expect("lookup");
    let choice = found.chosen.expect("the archive");
    install_own_with(
        &forge.conduct(),
        &path,
        &build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install");
    let key = s(&build).key();
    let old_key = Source::of(&larp_build(FORGE).expect("the old build")).key();
    assert_eq!(key, old_key);
    let folder = folder_name(&build, key).expect("a folder");
    assert!(
        path.join("tools")
            .join(&folder)
            .join(".installed.json")
            .is_file()
    );
    // A build with another program still names the same source, folder and saves id.
    let other = own::build_of(FORGE, Some("tool.exe")).expect("the other build");
    assert_eq!(s(&other).key(), old_key);
    assert_eq!(
        folder_name(&other, s(&other).key()).expect("a folder"),
        folder
    );
    let installed = installed(&path, &build).expect("installed");
    assert_eq!(installed_saves_id(&installed), repository_larp_id(old_key));
    // The settings reset of Sources leaves the own builds alone.
    let mut settings = Settings::default();
    settings.own_builds.add(FORGE, true);
    let before = settings.own_builds.clone();
    settings.reset(Section::Sources);
    assert_eq!(settings.own_builds, before);
}

#[test]
fn a_pick_of_another_file_is_kept_as_its_rule_and_downloads_nothing() {
    let forge = Forge::start();
    let build = own_build(FORGE);
    put_release(
        &forge,
        &build.repository,
        "v1",
        &[
            unserved("first.zip", 10),
            unserved("second.zip", 20),
            unserved("SHA256SUMS.txt", 30),
        ],
    );
    let found = lookup(&forge, &build, None, System::Linux, None).expect("lookup");
    let asked_before = forge.asked();
    assert!(found.chosen.is_none());
    assert_eq!(found.rows.len(), 2);
    assert_eq!(found.rows[0].name, "first.zip");
    assert_eq!(found.rows[0].size, 10);
    let choice = found.pick("second.zip").expect("the row's release");
    assert_eq!(choice.release().asset, "second.zip");
    assert_eq!(choice.release().size, 20);
    assert_eq!(
        found.rule_of("second.zip"),
        Some(FileRule::Name("second.zip".into()))
    );
    // The lookup asked the release list alone; no archive was downloaded.
    assert_eq!(forge.asked(), asked_before);
    // With that rule on the next release the same file is taken without asking.
    put_release(
        &forge,
        &build.repository,
        "v1",
        &[unserved("first.zip", 10), unserved("second.zip", 21)],
    );
    let rule = found.rule_of("second.zip").expect("the rule");
    let next = lookup(&forge, &build, Some(&rule), System::Linux, None).expect("lookup");
    assert_eq!(
        next.chosen.as_ref().map(|c| c.release().asset.as_str()),
        Some("second.zip")
    );
    // Later the repository put other bytes under the installed tag: an offer.
    let data = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(data.path());
    let path = data_folder.path().to_owned();
    let zip = zip_of(&[("bin/larp.exe", b"MZ larp")]);
    let forge = Forge::start();
    let mut asset = served(&forge, "second.zip", &zip);
    asset["id"] = json!(8);
    put_release(&forge, &build.repository, "v1", &[asset.clone()]);
    let found = lookup(&forge, &build, Some(&rule), System::Linux, None).expect("lookup");
    let choice = found.chosen.expect("the archive");
    let got = install_own_with(
        &forge.conduct(),
        &path,
        &build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("install");
    let installed = match got {
        OwnInstall::Installed(i) => i,
        OwnInstall::ChooseProgram { programs } => panic!("{programs:?}"),
    };
    assert_eq!(own_offer(&path, &build, &choice, Some(&installed)), None);
    let mut moved = asset.clone();
    moved["id"] = json!(9);
    put_release(&forge, &build.repository, "v1", &[moved]);
    let found = lookup(&forge, &build, Some(&rule), System::Linux, None).expect("lookup");
    let later = found.chosen.expect("the archive");
    let offer = own_offer(&path, &build, &later, Some(&installed)).expect("an offer");
    assert!(offer.changed);
    assert_eq!(offer.size, zip.len() as u64);
    // A newer release is an offer; the same one is not.
    assert_eq!(
        own_offer(&path, &build, &later, None),
        Some(Offer {
            version: "v1".into(),
            size: zip.len() as u64,
            changed: false,
        })
    );
}

#[test]
fn removing_an_own_build_takes_the_version_waiting_for_its_program() {
    let data = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(data.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build(FORGE);
    let two = zip_of(&[("tool.exe", b"MZ tool"), ("game.exe", b"MZ game")]);
    put_release(
        &forge,
        &build.repository,
        "v1",
        &[served(&forge, "fast.zip", &two)],
    );
    let found = lookup(&forge, &build, None, System::Linux, None).expect("lookup");
    let choice = found.chosen.expect("the one archive");
    let waiting = install_own_with(
        &forge.conduct(),
        &path,
        &build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("the waiting install");
    assert!(matches!(waiting, OwnInstall::ChooseProgram { .. }));
    let folder = path
        .join("tools")
        .join(folder_name(&build, s(&build).key()).expect("a folder"));
    assert!(folder.exists());
    assert!(pending_programs(&path, &build).is_some());
    remove(&data_folder, &build).expect("removed");
    assert!(!folder.exists(), "the waiting version goes with the card");
    assert_eq!(pending_programs(&path, &build), None);
}

#[test]
fn an_update_waiting_for_its_program_waits_and_a_newer_release_replaces_it() {
    let data = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(data.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build(FORGE);
    let first = zip_of(&[("game.exe", b"MZ game")]);
    put_release(
        &forge,
        &build.repository,
        "v1",
        &[served(&forge, "fast.zip", &first)],
    );
    let found = lookup(&forge, &build, None, System::Linux, None).expect("lookup v1");
    let choice = found.chosen.expect("the one archive");
    let installed_v1 = match install_own_with(
        &forge.conduct(),
        &path,
        &build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("v1")
    {
        OwnInstall::Installed(installed) => installed,
        OwnInstall::ChooseProgram { programs } => panic!("expected an install, got {programs:?}"),
    };
    let named = own::build_of(FORGE, Some("game.exe")).expect("the build");
    let second = zip_of(&[("alpha.exe", b"MZ a"), ("beta.exe", b"MZ b")]);
    put_release(
        &forge,
        &named.repository,
        "v2",
        &[served(&forge, "fast.zip", &second)],
    );
    let found = lookup(&forge, &named, None, System::Linux, None).expect("lookup v2");
    let choice_v2 = found.chosen.expect("the one archive");
    match install_own_with(
        &forge.conduct(),
        &path,
        &named,
        &choice_v2,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("v2")
    {
        OwnInstall::ChooseProgram { programs } => assert_eq!(programs, ["alpha.exe", "beta.exe"]),
        OwnInstall::Installed(installed) => panic!("expected a pick, got {installed:?}"),
    }
    // The pick still waits beside the version in use, and the waiting release is not offered
    // again for download.
    assert_eq!(
        installed(&path, &named).map(|installed| installed.version),
        Some("v1".to_owned())
    );
    assert_eq!(
        pending_programs(&path, &named),
        Some(vec!["alpha.exe".to_owned(), "beta.exe".to_owned()])
    );
    assert_eq!(
        pending_of(&path, &named).map(|(_, version)| version),
        Some("v2".to_owned())
    );
    assert_eq!(
        own_offer(&path, &named, &choice_v2, Some(&installed_v1)),
        None,
        "the waiting release is not offered again"
    );
    // A newer release is offered as every update is; taking it replaces the waiting one.
    let third = zip_of(&[("gamma.exe", b"MZ gamma")]);
    put_release_at(
        &forge,
        &named.repository,
        "v3",
        "2026-12-14T03:38:44Z",
        &[served(&forge, "fast.zip", &third)],
    );
    let found = lookup(&forge, &named, None, System::Linux, None).expect("lookup v3");
    let choice_v3 = found.chosen.expect("the one archive");
    let offer = own_offer(&path, &named, &choice_v3, Some(&installed_v1))
        .expect("an offer of the newer release");
    assert_eq!(offer.version, "v3");
    assert!(!offer.changed);
    match install_own_with(
        &forge.conduct(),
        &path,
        &named,
        &choice_v3,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("v3")
    {
        OwnInstall::Installed(installed) => {
            assert_eq!(installed.version, "v3");
            assert_eq!(installed.executable, Path::new("gamma.exe"));
        }
        OwnInstall::ChooseProgram { programs } => panic!("expected an install, got {programs:?}"),
    }
    assert_eq!(pending_programs(&path, &named), None);
    assert_eq!(
        installed(&path, &named).map(|installed| installed.version),
        Some("v3".to_owned())
    );
    let folder = path
        .join("tools")
        .join(folder_name(&named, s(&named).key()).expect("a folder"));
    assert!(!folder.join("v2").exists(), "the waiting version went");
    assert!(!folder.join("v1").exists(), "the version before went");
}

#[test]
fn a_newer_release_that_also_asks_replaces_the_waiting_pick() {
    let data = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(data.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build(FORGE);
    let first = zip_of(&[("game.exe", b"MZ game")]);
    put_release(
        &forge,
        &build.repository,
        "v1",
        &[served(&forge, "fast.zip", &first)],
    );
    let found = lookup(&forge, &build, None, System::Linux, None).expect("lookup v1");
    let choice = found.chosen.expect("the one archive");
    let installed_v1 = match install_own_with(
        &forge.conduct(),
        &path,
        &build,
        &choice,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("v1")
    {
        OwnInstall::Installed(installed) => installed,
        OwnInstall::ChooseProgram { programs } => panic!("expected an install, got {programs:?}"),
    };
    let named = own::build_of(FORGE, Some("game.exe")).expect("the build");
    let second = zip_of(&[("alpha.exe", b"MZ a"), ("beta.exe", b"MZ b")]);
    put_release(
        &forge,
        &named.repository,
        "v2",
        &[served(&forge, "fast.zip", &second)],
    );
    let found = lookup(&forge, &named, None, System::Linux, None).expect("lookup v2");
    let choice_v2 = found.chosen.expect("the one archive");
    match install_own_with(
        &forge.conduct(),
        &path,
        &named,
        &choice_v2,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("v2")
    {
        OwnInstall::ChooseProgram { programs } => assert_eq!(programs, ["alpha.exe", "beta.exe"]),
        OwnInstall::Installed(installed) => panic!("expected a pick, got {installed:?}"),
    }
    let third = zip_of(&[("delta.exe", b"MZ d"), ("epsilon.exe", b"MZ e")]);
    put_release_at(
        &forge,
        &named.repository,
        "v3",
        "2026-12-14T03:38:44Z",
        &[served(&forge, "fast.zip", &third)],
    );
    let found = lookup(&forge, &named, None, System::Linux, None).expect("lookup v3");
    let choice_v3 = found.chosen.expect("the one archive");
    assert!(own_offer(&path, &named, &choice_v3, Some(&installed_v1)).is_some());
    match install_own_with(
        &forge.conduct(),
        &path,
        &named,
        &choice_v3,
        &Cancel::default(),
        &mut |_| {},
    )
    .expect("v3")
    {
        OwnInstall::ChooseProgram { programs } => {
            assert_eq!(programs, ["delta.exe", "epsilon.exe"]);
        }
        OwnInstall::Installed(installed) => panic!("expected a pick, got {installed:?}"),
    }
    // The waiting pick is the newer release now; the version in use still plays.
    assert_eq!(
        pending_programs(&path, &named),
        Some(vec!["delta.exe".to_owned(), "epsilon.exe".to_owned()])
    );
    assert_eq!(
        pending_of(&path, &named).map(|(_, version)| version),
        Some("v3".to_owned())
    );
    assert_eq!(
        installed(&path, &named).map(|installed| installed.version),
        Some("v1".to_owned())
    );
    let folder = path
        .join("tools")
        .join(folder_name(&named, s(&named).key()).expect("a folder"));
    assert!(
        !folder.join("v2").exists(),
        "the replaced waiting version went"
    );
    let picked = pick_own_program_in(&path, &named, "delta.exe").expect("the pick");
    assert_eq!(picked.version, "v3");
    assert_eq!(picked.executable, Path::new("delta.exe"));
    assert_eq!(pending_programs(&path, &named), None);
    assert!(!folder.join("v1").exists(), "the version before went");
}

fn put_one(forge: &Forge, build: &Build, tag: &str, day: u32, zip: &[u8]) -> OwnChoice {
    put_release_at(
        forge,
        &build.repository,
        tag,
        &format!("2026-12-{day:02}T03:38:44Z"),
        &[served(forge, "fast.zip", zip)],
    );
    lookup(forge, build, None, System::Linux, None)
        .expect("lookup")
        .chosen
        .expect("the one archive")
}

fn run_own(
    forge: &Forge,
    path: &Path,
    build: &Build,
    choice: &OwnChoice,
) -> Result<OwnInstall, InstallError> {
    install_own_with(
        &forge.conduct(),
        path,
        build,
        choice,
        &Cancel::default(),
        &mut |_| {},
    )
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("folder");
    for entry in fs::read_dir(from).expect("read") {
        let entry = entry.expect("entry");
        let to = to.join(entry.file_name());
        if entry.file_type().expect("kind").is_dir() {
            copy_folder(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).expect("copy");
        }
    }
}

fn maker_folder_of(path: &Path, build: &Build) -> PathBuf {
    path.join("tools")
        .join(folder_name(build, s(build).key()).expect("a folder"))
}

/// v1 in use, v2 waiting, v3 installed, killed after the record and before `.pending.json`
/// went: gives the data folder, the build and the folder claimed for it.
fn killed_between_record_and_pending(root: &Path) -> (PathBuf, Build, DataFolder) {
    let data_folder = claimed(root);
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build(FORGE);
    let choice = put_one(
        &forge,
        &build,
        "v1",
        13,
        &zip_of(&[("game.exe", b"MZ game")]),
    );
    run_own(&forge, &path, &build, &choice).expect("v1");
    let named = own::build_of(FORGE, Some("game.exe")).expect("the build");
    let choice = put_one(
        &forge,
        &named,
        "v2",
        14,
        &zip_of(&[("alpha.exe", b"MZ a"), ("beta.exe", b"MZ b")]),
    );
    assert!(matches!(
        run_own(&forge, &path, &named, &choice).expect("v2"),
        OwnInstall::ChooseProgram { .. }
    ));
    let folder = maker_folder_of(&path, &named);
    let aside = root.join("aside");
    copy_folder(&folder.join("v2"), &aside.join("v2"));
    fs::copy(folder.join(PENDING), aside.join("pending")).expect("copy");
    let choice = put_one(
        &forge,
        &named,
        "v3",
        15,
        &zip_of(&[("gamma.exe", b"MZ gamma")]),
    );
    assert!(matches!(
        run_own(&forge, &path, &named, &choice).expect("v3"),
        OwnInstall::Installed(_)
    ));
    copy_folder(&aside.join("v2"), &folder.join("v2"));
    fs::copy(aside.join("pending"), folder.join(PENDING)).expect("copy");
    (path, named, data_folder)
}

#[test]
fn an_older_waiting_version_beside_a_newer_whole_one_in_use_is_a_leftover() {
    let root = tempfile::tempdir().expect("a test folder");
    let (path, named, _held) = killed_between_record_and_pending(root.path());
    assert_eq!(
        installed(&path, &named).map(|installed| installed.version),
        Some("v3".to_owned())
    );
    assert_eq!(pending_of(&path, &named), None, "v2 waits as a leftover");

    // A damaged v3 may be repaired by picking v2's program, so v2 still waits.
    let root = tempfile::tempdir().expect("a test folder");
    let (path, named, _held) = killed_between_record_and_pending(root.path());
    let folder = maker_folder_of(&path, &named);
    fs::remove_file(folder.join("v3/files/gamma.exe")).expect("damage v3");
    assert!(
        installed(&path, &named).is_some_and(|installed| installed.damaged),
        "v3 is damaged"
    );
    assert_eq!(
        pending_of(&path, &named).map(|(_, version)| version),
        Some("v2".to_owned()),
        "a damaged version keeps the waiting pick"
    );
}

#[test]
fn a_switch_off_before_the_pending_record_or_during_a_pick_keeps_the_version_in_use() {
    let root = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(root.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build(FORGE);
    let choice = put_one(
        &forge,
        &build,
        "v1",
        13,
        &zip_of(&[("game.exe", b"MZ game")]),
    );
    run_own(&forge, &path, &build, &choice).expect("v1");
    let named = own::build_of(FORGE, Some("game.exe")).expect("the build");
    let folder = maker_folder_of(&path, &named);
    let two = zip_of(&[("alpha.exe", b"MZ a"), ("beta.exe", b"MZ b")]);
    let choice = put_one(&forge, &named, "v2", 14, &two);
    let one = installed(&path, &named).expect("v1 in use");
    run_own(&forge, &path, &named, &choice).expect("v2");
    let pending = fs::read(folder.join(PENDING)).expect("pending");
    // Killed after the switch of the unpacked files, before the pending record.
    fs::remove_file(folder.join(PENDING)).expect("remove");
    fs::write(folder.join(PENDING_NEW), &pending[..20]).expect("half a record");
    assert_eq!(installed(&path, &named), Some(one.clone()));
    assert_eq!(pending_of(&path, &named), None);
    assert!(
        own_offer(&path, &named, &choice, Some(&one)).is_some(),
        "offered again"
    );
    run_own(&forge, &path, &named, &choice).expect("v2 again");
    assert_eq!(installed(&path, &named), Some(one.clone()));
    assert!(pending_of(&path, &named).is_some());
    // Two updates in a row that both ask; killed between the new pending record and the
    // clearing of the version that waited before.
    let choice3 = put_one(
        &forge,
        &named,
        "v3",
        15,
        &zip_of(&[("c.exe", b"MZ c"), ("d.exe", b"MZ d")]),
    );
    let aside = root.path().join("aside");
    copy_folder(&folder.join("v2"), &aside);
    run_own(&forge, &path, &named, &choice3).expect("v3");
    copy_folder(&aside, &folder.join("v2"));
    assert_eq!(
        pending_of(&path, &named).map(|(_, version)| version),
        Some("v3".to_owned())
    );
    assert_eq!(installed(&path, &named), Some(one));
    // Killed in the pick after its record, before the pending record went.
    let pending = fs::read(folder.join(PENDING)).expect("pending");
    pick_own_program_in(&path, &named, "d.exe").expect("the pick");
    assert!(!folder.join("v2").exists(), "the leftover went with it");
    fs::write(folder.join(PENDING), pending).expect("pending back");
    assert_eq!(pending_of(&path, &named), None);
    assert_eq!(
        installed(&path, &named).map(|installed| (installed.version, installed.executable)),
        Some(("v3".to_owned(), PathBuf::from("d.exe")))
    );
}

/// Windows makes no folder of most of these names, so an archive with one never unpacks there.
#[cfg(target_os = "linux")]
#[test]
fn an_update_whose_program_lies_in_an_odd_folder_keeps_the_version_in_use_playing() {
    for odd in [
        "Fast: 2/run.exe",
        "Fast \u{200d}/run.exe",
        "Fast /run.exe",
        "Fast./run.exe",
        "Fast?/run.exe",
    ] {
        let root = tempfile::tempdir().expect("a test folder");
        let data_folder = claimed(root.path());
        let path = data_folder.path().to_owned();
        let forge = Forge::start();
        let build = own_build(FORGE);
        let choice = put_one(
            &forge,
            &build,
            "v1",
            13,
            &zip_of(&[("game.exe", b"MZ game")]),
        );
        run_own(&forge, &path, &build, &choice).expect("v1");
        let named = own::build_of(FORGE, Some("game.exe")).expect("the build");
        // Two entries at the top, so that the odd folder is no wrapper.
        let choice = put_one(
            &forge,
            &named,
            "v2",
            14,
            &zip_of(&[("readme.txt", b"hi"), (odd, b"MZ run")]),
        );
        let ended = run_own(&forge, &path, &named, &choice);
        assert!(
            matches!(&ended, Err(InstallError::NoProgram { file }) if file == "fast.zip"),
            "{odd:?}: {ended:?}"
        );
        assert_eq!(
            installed(&path, &named).map(|installed| installed.version),
            Some("v1".to_owned()),
            "{odd:?}: the version in use stays"
        );
        let folder = maker_folder_of(&path, &named);
        assert!(folder.join("v1/files/game.exe").is_file(), "{odd:?}");
        assert!(
            !folder.join("v2").exists(),
            "{odd:?}: the broken version went"
        );
    }
}

#[test]
fn a_release_published_again_under_its_tag_with_an_earlier_time_still_waits() {
    for (what, day) in [("later", 16), ("same", 15), ("earlier", 14)] {
        let root = tempfile::tempdir().expect("a test folder");
        let data_folder = claimed(root.path());
        let path = data_folder.path().to_owned();
        let forge = Forge::start();
        let build = own_build(FORGE);
        let choice = put_one(
            &forge,
            &build,
            "v3",
            15,
            &zip_of(&[("game.exe", b"MZ game")]),
        );
        run_own(&forge, &path, &build, &choice).expect("v3");
        let named = own::build_of(FORGE, Some("game.exe")).expect("the build");
        let two = zip_of(&[("alpha.exe", b"MZ a"), ("beta.exe", b"MZ b")]);
        let choice = put_one(&forge, &named, "v3", day, &two);
        let now = installed(&path, &named).expect("v3 in use");
        assert!(
            own_offer(&path, &named, &choice, Some(&now)).is_some_and(|offer| offer.changed),
            "{what}: offered as changed"
        );
        assert!(matches!(
            run_own(&forge, &path, &named, &choice).expect("v3 again"),
            OwnInstall::ChooseProgram { .. }
        ));
        assert_eq!(
            pending_of(&path, &named).map(|(_, version)| version),
            Some("v3".to_owned()),
            "{what}: the pick waits"
        );
        assert!(
            own_offer(&path, &named, &choice, Some(&now)).is_none(),
            "{what}: nothing is offered again"
        );
    }
}

/// A kill in a pick leaves its pending record naming the version in use; an update that asks
/// keeps it, and asking again keeps the waiting release.
#[test]
fn an_update_that_asks_after_a_kill_in_a_pick_keeps_the_version_in_use_and_waits() {
    let root = tempfile::tempdir().expect("a test folder");
    let data_folder = claimed(root.path());
    let path = data_folder.path().to_owned();
    let forge = Forge::start();
    let build = own_build(FORGE);
    let two = zip_of(&[("alpha.exe", b"MZ a"), ("beta.exe", b"MZ b")]);
    let choice = put_one(&forge, &build, "v1", 13, &two);
    run_own(&forge, &path, &build, &choice).expect("v1");
    let folder = maker_folder_of(&path, &build);
    let pending = fs::read(folder.join(PENDING)).expect("pending");
    let named = own::build_of(FORGE, Some("alpha.exe")).expect("the build");
    pick_own_program_in(&path, &named, "alpha.exe").expect("the pick");
    fs::write(folder.join(PENDING), pending).expect("pending back");
    let other = zip_of(&[("c.exe", b"MZ c"), ("d.exe", b"MZ d")]);
    let choice = put_one(&forge, &named, "v2", 14, &other);
    run_own(&forge, &path, &named, &choice).expect("v2");
    assert_eq!(
        installed(&path, &named).map(|installed| (installed.version, installed.damaged)),
        Some(("v1".to_owned(), false)),
        "the version in use stays"
    );
    run_own(&forge, &path, &named, &choice).expect("v2 once more");
    assert_eq!(
        pending_of(&path, &named).map(|(_, version)| version),
        Some("v2".to_owned()),
        "the waiting release stays"
    );
}
