//! Whole titles on a drive of the test's own.

#![cfg(any(target_os = "linux", windows))]

mod console;
mod sets;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use sixstar::engine::find::{CONFIG_FILE, title_id};
use sixstar::engine::saves::{Build, Error, Kind, Saves};
use sixstar::engine::state::{Folders, Settings, State};

const TITLE: &str = "0000A1B2";
const SLOT: &str =
    "saves/0003000000000007/12345678-abcd-4321-aaaa-12340000a1b2/Trail~9ea77b0d371dc103";

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("parent")).expect("make folders");
    fs::write(path, bytes).expect("write file");
}

fn seed(title: &Path) {
    for (name, bytes) in [
        ("v1/manifest", "one"),
        ("v1/0", "first"),
        ("v2/manifest", "two"),
        ("v2/0", "second"),
        ("v2/1", "header"),
        ("v3.new/0", "pending"),
        ("v4/0", "no manifest"),
    ] {
        write(&title.join(SLOT).join(name), bytes.as_bytes());
    }
    write(&title.join("storage/extra"), &[0, 255]);
    write(&title.join("settings.ini"), b"size=4");
    fs::create_dir_all(title.join("storage/empty")).expect("empty folder");
}

fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut result = BTreeMap::new();
    let mut todo = vec![root.to_owned()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(folder).expect("list folder") {
            let path = entry.expect("entry").path();
            let bytes = if path.is_dir() {
                todo.push(path.clone());
                None
            } else if path.metadata().expect("file size").len() == 0 {
                // Windows does not permit even a read of a held lock's byte range.
                Some(Vec::new())
            } else {
                Some(fs::read(&path).expect("read file"))
            };
            result.insert(path.strip_prefix(root).expect("relative").to_owned(), bytes);
        }
    }
    result
}

struct Drive {
    _root: tempfile::TempDir,
    folders: Folders,
    game: PathBuf,
}

/// The person's data folder is resolved as the launcher resolves it, without the `\\?\`
/// prefix `canonicalize` adds on Windows.
#[cfg(windows)]
fn without_verbatim(path: PathBuf) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let prefix = [
        u16::from(b'\\'),
        u16::from(b'\\'),
        u16::from(b'?'),
        u16::from(b'\\'),
    ];
    if !wide.starts_with(&prefix) {
        return path;
    }
    let rest = &wide[prefix.len()..];
    let unc = [
        u16::from(b'U'),
        u16::from(b'N'),
        u16::from(b'C'),
        u16::from(b'\\'),
    ];
    if rest.starts_with(&unc) {
        let mut plain = vec![u16::from(b'\\'), u16::from(b'\\')];
        plain.extend_from_slice(&rest[unc.len()..]);
        return PathBuf::from(OsString::from_wide(&plain));
    }
    if rest.get(1) == Some(&u16::from(b':')) {
        return PathBuf::from(OsString::from_wide(rest));
    }
    path
}

/// `folder` as the launcher names it to the person.
fn resolved(folder: &Path) -> PathBuf {
    let resolved = fs::canonicalize(folder).expect("resolve the folder");
    #[cfg(windows)]
    let resolved = without_verbatim(resolved);
    resolved
}

impl Drive {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("drive");
        let resolved = resolved(root.path());
        let game = resolved.join("outer/inner");
        let folders = Folders {
            data: resolved.join("data"),
            config: resolved.join("config"),
        };
        write(
            &game.join(CONFIG_FILE),
            b"<Game><TitleId>a1b2</TitleId></Game>",
        );
        let exe = root.path().join("beside/start.exe");
        write(&exe, b"MZ");
        let mut settings = Settings::default();
        settings.game_folder = Some(game.clone());
        settings.game_exe = Some(exe);
        settings.save(&folders.config).expect("settings");
        Self {
            _root: root,
            folders,
            game,
        }
    }

    fn open(&self) -> State {
        State::open(self.folders.clone()).expect("claim")
    }

    fn shared(&self) -> PathBuf {
        self.folders.data.join("game/data").join(TITLE)
    }
}

fn saves(state: &mut State) -> Saves {
    Saves::open(state.judge().expect("data"), state.settings()).expect("saves")
}

fn build() -> Build {
    Build::official("r2")
}

#[test]
fn title_is_direct_xml_content_and_never_an_io_fallback() {
    let drive = Drive::new();
    let config = drive.game.join(CONFIG_FILE);
    for (body, id) in [
        ("<TitleId>0000A1B2</TitleId>", 0xa1b2),
        ("<TitleId> a1b2 </TitleId>", 0xa1b2),
        ("<TitleId>a&#49;&#x62;2</TitleId>", 0xa1b2),
        ("<TitleId><![CDATA[a1b2]]></TitleId>", 0xa1b2),
        ("<Other><TitleId>f</TitleId></Other>", 0),
        ("", 0),
    ] {
        fs::write(&config, format!("<Game>{body}</Game>")).unwrap();
        assert_eq!(title_id(&drive.game).unwrap(), id, "{body}");
    }
    for body in ["bad!", "123456789", "", "a</TitleId><TitleId>b"] {
        fs::write(&config, format!("<Game><TitleId>{body}</TitleId></Game>")).unwrap();
        title_id(&drive.game).unwrap_err();
    }
    fs::remove_file(config).unwrap();
    title_id(&drive.game).unwrap_err();
}

#[test]
fn private_choice_survives_restart_only_for_this_drive_title_and_build() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let shared = saves(&mut state);
    assert_eq!(shared.title(), drive.shared());
    let private = shared.separate().unwrap();
    assert_eq!(tree(&private.title()), tree(&shared.title()));
    private.select(state.settings_mut()).unwrap();
    state.settings_mut().automatic_backups = false;
    state.save().unwrap();
    drop((state, shared, private));
    let mut state = drive.open();
    let first = saves(&mut state);
    assert!(first.is_private());
    assert!(!state.settings().automatic_backups);
    fs::write(first.title().join("settings.ini"), b"private").unwrap();
    let kept = tree(&first.title());
    state.settings_mut().build = Some("ridge".into());
    let other = saves(&mut state);
    assert_eq!(other.title(), drive.shared());
    let second = other.separate().unwrap();
    assert_ne!(first.title(), second.title());
    assert_eq!(tree(&second.title()), tree(&drive.shared()));
    state.settings_mut().build = None;
    first.shared().select(state.settings_mut()).unwrap();
    let reattached = saves(&mut state).separate().unwrap();
    assert_eq!(tree(&reattached.title()), kept);
    reattached.select(state.settings_mut()).unwrap();
    state.settings_mut().data_folder = Some(drive.folders.data.with_file_name("other"));
    state.save().unwrap();
    drop((state, first, second, other, reattached));
    let mut state = drive.open();
    assert!(!saves(&mut state).is_private());
    state.settings_mut().data_folder = None;
    state.save().unwrap();
    drop(state);
    let mut state = drive.open();
    assert_eq!(tree(&saves(&mut state).title()), kept);
    fs::write(drive.game.join(CONFIG_FILE), b"<Game/>").unwrap();
    assert!(!saves(&mut state).is_private());
}

#[test]
fn a_removed_build_keeps_its_own_save_set_and_reattaches() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    state.settings_mut().build = Some("fast".into());
    let shared = saves(&mut state);
    let private = shared.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let kept = tree(&private.title());
    let data = state.judge().unwrap();
    let entry = sixstar::engine::list::Build {
        id: "fast".into(),
        name: "Fast".into(),
        line: String::new(),
        repository: "https://forge.example/maker/fast".into(),
        executable: "bin/run.exe".into(),
        tag_prefix: None,
        tag_suffix: None,
        other_suffixes: Vec::new(),
        archive_name: None,
        archive_parts: None,
        systems: vec![sixstar::engine::list::System::Linux],
        makers: Vec::new(),
        not_makers: Vec::new(),
        rules: sixstar::engine::list::Rules::default(),
        direct3d: None,
        engine: sixstar::engine::list::Engine::Larp,
    };
    sixstar::engine::builds::remove(&data, &entry).unwrap();
    assert_eq!(private.inspect().unwrap().stored, ["fast"]);
    drop((data, state, shared, private));
    let mut state = drive.open();
    let back = saves(&mut state);
    assert!(back.is_private());
    assert_eq!(tree(&back.title()), kept);
}

#[test]
fn private_choices_of_two_builds_stay_saved() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    for id in ["alpha", "beta"] {
        state.settings_mut().build = Some(id.to_owned());
        let shared = saves(&mut state);
        let private = shared.separate().unwrap();
        private.select(state.settings_mut()).unwrap();
        state.save().unwrap();
    }
    drop(state);
    let mut state = drive.open();
    state.settings_mut().build = Some("alpha".into());
    let alpha = saves(&mut state);
    assert!(alpha.is_private());
    assert_eq!(alpha.inspect().unwrap().stored, ["alpha", "beta"]);
    let shared = alpha.shared();
    shared.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    drop((state, alpha, shared));
    let mut state = drive.open();
    assert!(!saves(&mut state).is_private());
    state.settings_mut().build = Some("beta".into());
    assert!(saves(&mut state).is_private());
}

/// The larp of a repository link plays the shared set unless the person chooses otherwise; its
/// private choice, set and record belong to that link alone, never the official larp's.
#[cfg(target_os = "linux")]
#[test]
fn a_repository_larps_saves_belong_to_its_link_alone() {
    use serde_json::Value;

    const LINK: &str = "https://forge.example/maker/larp";
    const LINK_ID: &str = "larp-64be97e313cbac9005a9b7054a6db4b1";
    const LINK_SET: &str =
        "build-6c6172702d3634626539376533313363626163393030356139623730353461366462346231";

    let drive = Drive::new();
    seed(&drive.shared());
    let title = title_id(&drive.game).expect("the title");
    let base = drive.folders.data.join("save-store").join(TITLE);
    let official_set = base.join("sets/larp");

    // The link's larp is installed here, as the window's install leaves it.
    let link_build = sixstar::engine::builds::larp_build(LINK).expect("a repository link");
    let source = sixstar::engine::builds::Source::of(&link_build);
    let maker = drive
        .folders
        .data
        .join("tools")
        .join(format!("maker-{}", source.key()));
    write(&maker.join("v2.0.0/files/bin/larp.exe"), b"MZ");
    write(
        &maker.join("v2.0.0/record.json"),
        &serde_json::to_vec(&serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": [[std::ffi::OsString::from("bin/larp.exe"), {
                "File": {
                    "size": 2,
                    "sha256": "9b8db510ef42b8ed54a3712636fda55a4f8cfcd5493e20b74ab00cd4f3979f2d",
                    "executable": false,
                }
            }]],
        }))
        .expect("the version's record"),
    );
    let installed = serde_json::json!({
        "source": source,
        "version": "v2.0.0",
        "published": 1,
        "fraction": "",
        "alternate": false,
        "sha256": "0".repeat(64),
    });
    write(
        &maker.join(".installed.json"),
        installed.to_string().as_bytes(),
    );

    // The official larp has private saves of its own before any link is set.
    let mut state = drive.open();
    let official = saves(&mut state).separate().unwrap();
    official.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    assert_eq!(official.root(), official_set);
    let official_bytes = tree(&official_set);

    // With an own build added, installed and confirmed, it starts on the shared set: the official
    // larp's private choice and set are not read.
    state.settings_mut().own_builds.add(LINK, true);
    state
        .settings_mut()
        .own_builds
        .set_program(&link_build.id, "bin/larp.exe");
    state.settings_mut().build = Some(link_build.id);
    state.save().unwrap();
    let linked = saves(&mut state);
    assert!(
        !linked.is_private(),
        "the link's larp starts on the shared set"
    );
    assert_eq!(linked.root(), drive.folders.data.join("game/data"));
    assert!(
        !state
            .settings()
            .uses_private_saves(&drive.folders.data, title)
    );
    assert_eq!(tree(&official_set), official_bytes);

    // Its own private choice makes a set of its own, under its own id.
    let private = linked.separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    assert!(
        state
            .settings()
            .uses_private_saves(&drive.folders.data, title)
    );
    assert_eq!(private.root(), base.join("sets").join(LINK_SET));
    assert_eq!(tree(&private.title()), tree(&drive.shared()));
    assert_eq!(private.inspect().unwrap().stored, ["", LINK_ID]);
    assert_eq!(tree(&official_set), official_bytes);

    // What was played is recorded for the link's larp alone.
    let linked_build = Build {
        id: Some(LINK_ID.to_owned()),
        name: "larp".to_owned(),
        version: "v2.0.0".to_owned(),
        repository: None,
    };
    let session = private.before(&linked_build, false).unwrap();
    session.started().unwrap();
    drop(session);
    let link_record = base.join("played/private").join(LINK_SET);
    assert!(link_record.is_file());
    assert!(!base.join("played/private/larp").exists());
    let played: Value = serde_json::from_slice(&fs::read(&link_record).unwrap()).unwrap();
    assert_eq!(played["id"], LINK_ID);

    // Back to the official larp: its own private choice, set and record are still its own.
    state.settings_mut().build = None;
    state.save().unwrap();
    let back = saves(&mut state);
    assert!(back.is_private());
    assert_eq!(back.root(), official_set);
    assert_eq!(back.title(), official_set.join(TITLE));
    assert_eq!(tree(&official_set), official_bytes);
    let session = back.before(&build(), false).unwrap();
    session.started().unwrap();
    drop(session);
    let official_record = base.join("played/private/larp");
    assert!(official_record.is_file());
    let played: Value = serde_json::from_slice(&fs::read(&official_record).unwrap()).unwrap();
    assert!(played["id"].is_null());
    assert!(link_record.is_file());
}

/// A 0.1.0 settings file with the link, its larp installed and played, with separate saves,
/// opens as the same own build: the same separate set, record and files stay where they were,
/// and the old fields leave on the next save.
#[cfg(target_os = "linux")]
#[test]
fn an_old_link_settings_file_keeps_its_separate_saves_and_played_record() {
    use serde_json::Value;
    use sixstar::engine::builds;

    const LINK: &str = "https://forge.example/maker/larp";
    const LINK_ID: &str = "larp-64be97e313cbac9005a9b7054a6db4b1";
    const LINK_SET: &str =
        "build-6c6172702d3634626539376533313363626163393030356139623730353461366462346231";

    let drive = Drive::new();
    seed(&drive.shared());
    let link_build = builds::larp_build(LINK).expect("a repository link");
    let source = builds::Source::of(&link_build);
    let maker = drive
        .folders
        .data
        .join("tools")
        .join(format!("maker-{}", source.key()));
    write(&maker.join("v2.0.0/files/bin/larp.exe"), b"MZ");
    write(
        &maker.join("v2.0.0/record.json"),
        &serde_json::to_vec(&serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": [[std::ffi::OsString::from("bin/larp.exe"), {
                "File": {
                    "size": 2,
                    "sha256": "9b8db510ef42b8ed54a3712636fda55a4f8cfcd5493e20b74ab00cd4f3979f2d",
                    "executable": false,
                }
            }]],
        }))
        .expect("the version's record"),
    );
    let installed = serde_json::json!({
        "source": source,
        "version": "v2.0.0",
        "published": 1,
        "fraction": "",
        "alternate": false,
        "sha256": "0".repeat(64),
    });
    write(
        &maker.join(".installed.json"),
        installed.to_string().as_bytes(),
    );

    // Separate saves for the link larp, as 0.1.0 stored them, with a save in the set.
    let mut state = drive.open();
    state.settings_mut().own_builds.add(LINK, true);
    state
        .settings_mut()
        .own_builds
        .set_program(&link_build.id, "bin/larp.exe");
    state.settings_mut().build = Some(link_build.id);
    state.save().unwrap();
    let private = saves(&mut state).separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let set_root = private.title();
    let kept = tree(&set_root);
    drop(private);
    drop(state);

    // The settings file 0.1.0 wrote: the link in sources and its yes in confirmed_larp, no own
    // builds and no build choice of the newer version.
    let path = drive.folders.config.join("settings.json");
    let mut old: Value =
        serde_json::from_slice(&fs::read(&path).expect("the settings file")).expect("JSON");
    let fields = old.as_object_mut().expect("the settings by name");
    fields.remove("own_builds");
    fields.remove("build");
    old["sources"]["larp_repository"] = serde_json::json!(LINK);
    old["confirmed_larp"] = serde_json::to_value(&source).expect("the source");
    write(&path, old.to_string().as_bytes());

    // Opening migrates in memory and moves nothing; the same separate set is still the larp's.
    let mut state = State::open(drive.folders.clone()).expect("open");
    {
        let settings = state.settings();
        let entry = settings
            .own_builds
            .find_repository(LINK)
            .expect("the own build");
        assert!(entry.confirmed);
        assert_eq!(entry.file_rule, Some(builds::FileRule::Larp));
        assert_eq!(entry.program.as_deref(), Some("bin/larp.exe"));
        assert_eq!(settings.build.as_deref(), Some(LINK_ID));
    }
    let data = state.judge().expect("data");
    let saves = Saves::open(data, state.settings()).expect("the saves");
    assert!(saves.is_private());
    assert_eq!(saves.title(), set_root);
    assert_eq!(tree(&saves.title()), kept);
    assert_eq!(
        saves.root(),
        drive
            .folders
            .data
            .join("save-store")
            .join(TITLE)
            .join("sets")
            .join(LINK_SET)
    );
    saves.check().expect("the separate saves are whole");
    drop(saves);

    // The next save writes the own build and leaves the old fields out.
    state.save().unwrap();
    let written: Value =
        serde_json::from_slice(&fs::read(&path).expect("the settings file")).expect("JSON");
    assert!(written.get("confirmed_larp").is_none(), "{written}");
    assert!(
        written["sources"].get("larp_repository").is_none(),
        "{written}"
    );
    assert_eq!(written["own_builds"][0]["repository"], LINK);
    assert_eq!(written["build"], LINK_ID);
    assert!(
        written["private_saves"]
            .as_array()
            .expect("the choices")
            .iter()
            .any(|choice| choice["build"] == LINK_ID)
    );
}

/// Removing an own build takes its files and leaves its separate saves; adding the same link
/// again asks again and finds the same set.
#[cfg(target_os = "linux")]
#[test]
fn removing_an_own_build_leaves_its_saves_and_adding_it_again_finds_them() {
    use sixstar::engine::builds;

    const LINK: &str = "https://forge.example/maker/larp";

    let drive = Drive::new();
    seed(&drive.shared());
    let link_build = builds::larp_build(LINK).expect("a repository link");
    let source = builds::Source::of(&link_build);
    let maker = drive
        .folders
        .data
        .join("tools")
        .join(format!("maker-{}", source.key()));
    write(&maker.join("v2.0.0/files/bin/larp.exe"), b"MZ");
    write(
        &maker.join("v2.0.0/record.json"),
        &serde_json::to_vec(&serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": [[std::ffi::OsString::from("bin/larp.exe"), {
                "File": {
                    "size": 2,
                    "sha256": "9b8db510ef42b8ed54a3712636fda55a4f8cfcd5493e20b74ab00cd4f3979f2d",
                    "executable": false,
                }
            }]],
        }))
        .expect("the version's record"),
    );
    let installed = serde_json::json!({
        "source": source,
        "version": "v2.0.0",
        "published": 1,
        "fraction": "",
        "alternate": false,
        "sha256": "0".repeat(64),
    });
    write(
        &maker.join(".installed.json"),
        installed.to_string().as_bytes(),
    );

    let mut state = drive.open();
    state.settings_mut().own_builds.add(LINK, true);
    state
        .settings_mut()
        .own_builds
        .set_program(&link_build.id, "bin/larp.exe");
    state.settings_mut().build = Some(link_build.id.clone());
    state.save().unwrap();
    let private = saves(&mut state).separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    state.save().unwrap();
    let set_root = private.title();
    write(&set_root.join("progress"), b"kept");
    let before = tree(&set_root);
    let data = state.judge().expect("data");
    builds::remove(&data, &link_build).expect("remove");
    assert!(!maker.exists(), "the files and card go");
    assert_eq!(tree(&set_root), before, "the saves stay");
    state
        .settings_mut()
        .own_builds
        .remove(&link_build.id)
        .expect("the entry");
    state.settings_mut().build = None;
    state.save().unwrap();
    drop((state, data, private));

    // Adding the same link again asks again (its entry starts unconfirmed) and finds the set.
    let mut state = drive.open();
    state.settings_mut().own_builds.add(LINK, false);
    let entry = state
        .settings_mut()
        .own_builds
        .find_repository(LINK)
        .expect("the entry");
    assert!(!entry.confirmed, "adding again asks again");
    assert!(state.settings_mut().own_builds.confirm(LINK));
    state
        .settings_mut()
        .own_builds
        .set_program(&link_build.id, "bin/larp.exe");
    state.settings_mut().build = Some(link_build.id);
    state.save().unwrap();
    let again = saves(&mut state);
    assert!(again.is_private());
    assert_eq!(again.title(), set_root);
    assert_eq!(tree(&again.title()), before);
}

/// A backup of the link's larp carries the repository the link names, and a backup made before
/// the field existed still reads and still protects the saves.
#[cfg(target_os = "linux")]
#[test]
fn a_backup_of_the_links_larp_names_its_repository_and_old_ones_still_read() {
    use serde_json::Value;
    use sixstar::engine::builds;
    use sixstar::engine::saves::{Destination, Source};

    const LINK: &str = "https://forge.example/maker/larp";
    const LINK_ID: &str = "larp-64be97e313cbac9005a9b7054a6db4b1";

    let drive = Drive::new();
    seed(&drive.shared());
    let link_build = builds::larp_build(LINK).expect("a repository link");
    let source = builds::Source::of(&link_build);
    let maker = drive
        .folders
        .data
        .join("tools")
        .join(format!("maker-{}", source.key()));
    write(&maker.join("v2.0.0/files/bin/larp.exe"), b"MZ");
    write(
        &maker.join("v2.0.0/record.json"),
        &serde_json::to_vec(&serde_json::json!({
            "sha256": "0".repeat(64),
            "kind": "Zip",
            "entries": [[std::ffi::OsString::from("bin/larp.exe"), {
                "File": {
                    "size": 2,
                    "sha256": "9b8db510ef42b8ed54a3712636fda55a4f8cfcd5493e20b74ab00cd4f3979f2d",
                    "executable": false,
                }
            }]],
        }))
        .expect("the version's record"),
    );
    let installed = serde_json::json!({
        "source": source,
        "version": "v2.0.0",
        "published": 1,
        "fraction": "",
        "alternate": false,
        "sha256": "0".repeat(64),
    });
    write(
        &maker.join(".installed.json"),
        installed.to_string().as_bytes(),
    );
    let mut state = drive.open();
    state.settings_mut().own_builds.add(LINK, true);
    state
        .settings_mut()
        .own_builds
        .set_program(&link_build.id, "bin/larp.exe");
    state.settings_mut().build = Some(link_build.id);
    state.save().unwrap();
    let store = saves(&mut state);
    let build = Build {
        id: Some(LINK_ID.to_owned()),
        name: "larp".to_owned(),
        version: "v2.0.0".to_owned(),
        repository: None,
    };
    let session = store.before(&build, false).unwrap();
    drop(session);
    let backup = store.list().unwrap().remove(0);
    assert_eq!(backup.kind, Kind::BeforeVersion);
    assert_eq!(backup.build.repository.as_deref(), Some(LINK));

    // An old record without the repository field still reads.
    let folder = backup
        .contents()
        .parent()
        .expect("the backup's folder")
        .to_owned();
    let record = folder.join("record.json");
    let mut saved: Value =
        serde_json::from_slice(&fs::read(&record).expect("the record")).expect("the record JSON");
    assert_eq!(saved["build"]["repository"], LINK);
    saved["build"]
        .as_object_mut()
        .expect("the build's keys")
        .remove("repository");
    let bytes = serde_json::to_vec(&saved).expect("the record bytes");
    fs::write(&record, &bytes).expect("write the old record");
    let sum = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &bytes);
    let hex: String = sum
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let name = folder
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a folder name");
    let moved = folder.with_file_name(format!(
        "{}-{hex}",
        name.rsplit_once('-').expect("the digest").0
    ));
    fs::rename(&folder, &moved).expect("rename to the new digest");
    let old = store.list().unwrap().remove(0);
    assert_eq!(old.build.repository, None);
    assert_eq!(old.build.version, "v2.0.0");

    // The old backup already protects the saves: no second one is made.
    drop(store.before(&build, false).unwrap());
    assert_eq!(store.list().unwrap().len(), 1);

    // The copy a move makes of the saves it replaces names the repository too.
    let named = store.copy(Source::Shared, None).unwrap();
    store
        .move_named(&named, Destination::Shared, &build)
        .unwrap();
    let safety = store.list().unwrap().remove(0);
    assert_eq!(safety.kind, Kind::Safety);
    assert_eq!(safety.build.repository.as_deref(), Some(LINK));
}

#[test]
fn restore_recreates_a_missing_shared_game_folder() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let wanted = tree(&backup.contents());
    fs::remove_dir_all(drive.folders.data.join("game")).unwrap();
    store.restore(&backup).unwrap();
    assert_eq!(tree(&drive.shared()), wanted);
}

#[test]
fn restore_preserves_the_oldest_choice_the_latest_game_and_the_safety_copy() {
    let drive = Drive::new();
    let mut state = drive.open();
    let store = saves(&mut state);
    assert_eq!(store.backup(&build(), Kind::Manual).unwrap(), None);
    seed(&drive.shared());
    let old = tree(&drive.shared());
    let chosen = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let game = store.backup(&build(), Kind::AfterGame).unwrap().unwrap();
    for number in 1..=3 {
        fs::write(drive.shared().join("settings.ini"), [number]).unwrap();
        store.backup(&build(), Kind::Manual).unwrap().unwrap();
    }
    let current = tree(&drive.shared());
    let before = store.list().unwrap();
    assert_eq!(before.len(), 5);
    store.restore(&chosen).unwrap();
    assert_eq!(tree(&drive.shared()), old);
    let after = store.list().unwrap();
    assert_eq!(after[0].kind, Kind::Safety);
    assert_eq!(tree(&after[0].contents()), current);
    assert_eq!(
        after[1..],
        [before[0].clone(), before[1].clone(), game, chosen]
    );
    store.restore(&after[0]).unwrap();
    assert_eq!(tree(&drive.shared()), current);
}

#[test]
fn missing_private_set_stays_blocked_until_its_own_backup_is_restored() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let private = saves(&mut state).separate().unwrap();
    private.select(state.settings_mut()).unwrap();
    let backup = private.backup(&build(), Kind::Manual).unwrap().unwrap();
    fs::remove_dir_all(private.root()).unwrap();
    assert!(matches!(private.check(), Err(Error::Missing)));
    fs::create_dir_all(private.title()).unwrap();
    assert!(matches!(private.check(), Err(Error::Missing)));
    fs::remove_dir_all(private.root()).unwrap();
    private.restore(&backup).unwrap();
    private.check().unwrap();
    assert_eq!(tree(&private.title()), tree(&drive.shared()));
}

#[test]
fn changed_missing_or_extra_bytes_refuse_before_the_safety_copy() {
    for damage in ["changed", "missing", "extra"] {
        let drive = Drive::new();
        seed(&drive.shared());
        let store = saves(&mut drive.open());
        let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
        let file = backup.contents().join("settings.ini");
        match damage {
            "changed" => fs::write(file, b"size=5").unwrap(),
            "missing" => fs::remove_file(file).unwrap(),
            _ => fs::write(backup.contents().join("extra"), b"new").unwrap(),
        }
        let before = tree(&drive.folders.data);
        assert!(matches!(store.restore(&backup), Err(Error::Integrity)));
        assert_eq!(tree(&drive.folders.data), before);
        assert_eq!(store.list().unwrap(), [backup]);
    }
}

#[test]
fn longest_names_rotate_and_round_trip_without_truncating_identity() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    state.settings_mut().build = Some("d".repeat(64));
    let store = saves(&mut state).separate().unwrap();
    let release = Build {
        id: state.settings().build.clone(),
        name: "Downhill".into(),
        version: "x".repeat(100),
        repository: None,
    };
    let mut written = Vec::new();
    for number in 1..=6 {
        fs::write(store.title().join("settings.ini"), [number]).unwrap();
        written.insert(0, store.backup(&release, Kind::Manual).unwrap().unwrap());
    }
    assert_eq!(store.list().unwrap(), written[..5]);
    assert_eq!(written[4].build, release);
    store.restore(&written[4]).unwrap();
    assert_eq!(fs::read(store.title().join("settings.ini")).unwrap(), [2]);
    let protected = tree(&store.title());
    let session = store.before(&release, false).unwrap();
    session.started().unwrap();
    assert_eq!(session.ended().unwrap(), None);
    let rows = store.list().unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0].kind, Kind::BeforeVersion);
    assert_eq!(rows[0].build, release);
    assert_eq!(tree(&rows[0].contents()), protected);
    fs::write(store.title().join("settings.ini"), b"later").unwrap();
    store.restore(&rows[0]).unwrap();
    assert_eq!(tree(&store.title()), protected);
    let kept = store.list().unwrap();
    assert_eq!(kept[1], rows[0]);
    assert_eq!(kept[0].kind, Kind::Safety);
    assert_eq!(
        fs::read(kept[0].contents().join("settings.ini")).unwrap(),
        b"later"
    );
}

#[test]
fn uncertain_recovery_at_game_end_cannot_publish_or_rotate_a_backup() {
    let drive = Drive::new();
    seed(&drive.shared());
    let store = saves(&mut drive.open());
    let session = store.before(&build(), true).unwrap();
    session.started().unwrap();
    fs::write(store.title().join("settings.ini"), b"after").unwrap();
    let fault = drive
        .folders
        .data
        .join("save-store")
        .join(TITLE)
        .join("finished");
    write(&fault.join("unknown"), b"keep");
    let before = tree(&drive.folders.data);
    assert!(matches!(session.ended(), Err(Error::Recovery)));
    assert_eq!(tree(&drive.folders.data), before);
    fs::remove_file(fault.join("unknown")).unwrap();
    let next = store.before(&build(), true).unwrap();
    next.started().unwrap();
    let saved = next.ended().unwrap().unwrap();
    let rows = store.list().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], saved);
    assert_eq!(saved.kind, Kind::AfterGame);
    assert_eq!(tree(&saved.contents()), tree(&drive.shared()));
    assert_eq!(rows[1].kind, Kind::BeforeVersion);
    assert_eq!(
        fs::read(rows[1].contents().join("settings.ini")).unwrap(),
        b"size=4"
    );
}

/// The folder of before stays aside, so that no drive gives its number to the new one.
#[test]
fn a_game_that_makes_its_save_folders_anew_still_gets_its_backup() {
    for remade in ["a slot", "a version of it", "the title", "every title"] {
        let drive = Drive::new();
        seed(&drive.shared());
        let store = saves(&mut drive.open());
        let session = store.before(&build(), true).unwrap();
        session.started().unwrap();
        let folder = match remade {
            "a slot" => drive.shared().join(SLOT),
            "a version of it" => drive.shared().join(SLOT).join("v1"),
            "the title" => drive.shared(),
            _ => store.root(),
        };
        fs::rename(&folder, drive.game.with_file_name("aside")).unwrap();
        seed(&drive.shared());
        write(&drive.shared().join(SLOT).join("v1/0"), b"anew");
        let saved = session.ended().unwrap().expect(remade);
        assert_eq!(saved.kind, Kind::AfterGame);
        assert_eq!(tree(&saved.contents()), tree(&drive.shared()));
        assert_eq!(store.list().unwrap()[0], saved);
    }
}

#[test]
fn another_titles_folder_or_a_link_in_place_of_the_saves_gets_no_backup() {
    let mut swaps = vec!["title", "folder"];
    if cfg!(unix) {
        swaps.extend(["linked title", "linked folder"]);
    }
    for swap in swaps {
        let drive = Drive::new();
        seed(&drive.shared());
        let other = drive.shared().with_file_name("0000002A");
        seed(&other);
        write(&other.join(SLOT).join("v1/0"), b"another title's");
        let theirs = tree(&other);
        let store = saves(&mut drive.open());
        let session = store.before(&build(), true).unwrap();
        session.started().unwrap();
        let before = store.root().join("aside");
        let (ours, taken) = if swap.ends_with("title") {
            (drive.shared(), other.clone())
        } else {
            (drive.shared().join("saves"), other.join("saves"))
        };
        fs::rename(&ours, before).unwrap();
        if swap.starts_with("linked") {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&taken, &ours).unwrap();
        } else {
            fs::rename(&taken, &ours).unwrap();
        }
        let refused = session.ended();
        assert!(
            matches!(refused, Err(Error::Changed | Error::Unsafe)),
            "{swap}: {refused:?}"
        );
        if swap.starts_with("linked") {
            assert_eq!(tree(&other), theirs, "{swap}");
        }
        let base = drive.folders.data.join("save-store").join(TITLE);
        let kept = fs::read_dir(base.join("backups")).unwrap().count();
        assert_eq!(kept, 1, "{swap}: the copy before the version alone");
    }
}

/// The newest backup counts whatever made it and whichever build played, and only one of the same
/// set does.
#[test]
fn a_game_that_changed_nothing_adds_no_backup() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let official = saves(&mut state);
    state.settings_mut().build = Some("ridge".into());
    let other = saves(&mut state);
    let ridge = Build {
        id: Some("ridge".into()),
        name: "Ridge".into(),
        version: "r1".into(),
        repository: None,
    };
    let settings = drive.shared().join("settings.ini");
    let play = |store: &Saves, build: &Build, change: Option<&[u8]>| {
        let session = store.before(build, true).unwrap();
        session.started().unwrap();
        if let Some(bytes) = change {
            fs::write(&settings, bytes).unwrap();
        }
        session.ended().unwrap()
    };
    // The copies before the two versions are the newest here.
    assert_eq!(play(&official, &build(), None), None);
    assert_eq!(play(&other, &ridge, None), None);
    let kinds = || -> Vec<Kind> {
        let rows = official.list().unwrap();
        rows.into_iter().map(|row| row.kind).collect()
    };
    assert_eq!(kinds(), [Kind::BeforeVersion, Kind::BeforeVersion]);
    // The other build's game, then a backup by hand.
    let played = play(&other, &ridge, Some(b"later")).unwrap();
    assert_eq!(played.kind, Kind::AfterGame);
    assert_eq!(play(&official, &build(), None), None);
    let manual = official.backup(&build(), Kind::Manual).unwrap().unwrap();
    assert_eq!(play(&other, &ridge, None), None);
    assert_eq!(official.list().unwrap()[..2], [manual, played]);
    // By hand one is made also of the same bytes.
    let newest = official.backup(&build(), Kind::Manual).unwrap().unwrap();

    // Bytes that only another set's newest backup holds are not backed up for this one.
    let own = other.separate().unwrap();
    fs::write(own.title().join("settings.ini"), b"its own").unwrap();
    let private = own.backup(&ridge, Kind::Manual).unwrap().unwrap();
    let shared = play(&official, &build(), Some(b"its own")).unwrap();
    assert_eq!(tree(&shared.contents()), tree(&private.contents()));
    assert_eq!(
        official.list().unwrap()[..3],
        [shared.clone(), private, newest]
    );

    // A damaged backup holds nothing.
    fs::write(shared.contents().join("settings.ini"), b"broken").unwrap();
    let again = play(&official, &build(), None).unwrap();
    assert_eq!(
        fs::read(again.contents().join("settings.ini")).unwrap(),
        b"its own"
    );
}

/// The shared set, and a set of its own of each of two builds.
#[test]
fn a_new_backup_pushes_out_only_older_ones_of_its_own_set() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let shared = saves(&mut state);
    let game = shared.backup(&build(), Kind::AfterGame).unwrap().unwrap();
    let fill = |store: &Saves, build: &Build, count: u8| -> Vec<_> {
        let made = (0..count).map(|number| {
            fs::write(store.title().join("settings.ini"), [number]).unwrap();
            store.backup(build, Kind::Manual).unwrap().unwrap()
        });
        let mut made: Vec<_> = made.collect();
        made.reverse();
        made
    };
    let rows = |store: &Saves, private: bool, id: Option<&str>| -> Vec<_> {
        let rows = store.list().unwrap().into_iter();
        rows.filter(|row| row.private == private && (!private || row.build.id.as_deref() == id))
            .collect()
    };
    let of_shared = fill(&shared, &build(), 4);
    let mut own = Vec::new();
    for id in ["ridge", "delta"] {
        state.settings_mut().build = Some(id.to_owned());
        let store = saves(&mut state).separate().unwrap();
        let build = Build {
            id: Some(id.to_owned()),
            name: id.to_owned(),
            version: "r1".into(),
            repository: None,
        };
        let made = fill(&store, &build, 7);
        assert_eq!(rows(&store, true, Some(id)), made[..5], "{id}");
        own.push((id, store, build, made));
    }
    // Neither set of the builds took anything from another one.
    let expected: Vec<_> = of_shared.iter().chain([&game]).cloned().collect();
    assert_eq!(rows(&shared, false, None), expected);
    assert_eq!(shared.list().unwrap().len(), 15);

    // A restore in a set keeps the one chosen, and its safety copy pushes out one of that set.
    let (id, store, build, made) = &own[0];
    shared.restore(&made[4]).unwrap();
    assert_eq!(
        fs::read(store.title().join("settings.ini")).unwrap(),
        [2],
        "the third of seven"
    );
    let after = rows(store, true, Some(*id));
    assert_eq!(after[0].kind, Kind::Safety);
    assert_eq!(after[1..], [&made[..3], &made[4..5]].concat());
    // Any build plays the shared set, whose newest backup after a game stays.
    let mut played = build.clone();
    played.name = "Ridge".into();
    state.settings_mut().build = Some((*id).to_owned());
    let by_build = saves(&mut state).shared();
    let newest = fill(&by_build, &played, 1);
    let after = rows(&shared, false, None);
    assert_eq!(after[..1], newest);
    assert_eq!(after[1..], [&of_shared[..3], &[game]].concat());
    let (id, store, _, made) = &own[1];
    assert_eq!(rows(store, true, Some(*id)), made[..5]);
}

#[test]
fn what_a_person_does_in_the_store_never_stops_a_start() {
    for change in [
        "file among the backups",
        "renamed backup",
        "copied backup",
        "no record",
        "changed record",
        "file in the store",
        "file among the sets",
        "copied set",
        "changed version record",
    ] {
        let drive = Drive::new();
        seed(&drive.shared());
        let store = saves(&mut drive.open());
        store.separate().unwrap();
        let session = store.before(&build(), false).unwrap();
        session.started().unwrap();
        drop(session);
        let backup = store.list().unwrap().remove(0);
        let base = drive.folders.data.join("save-store").join(TITLE);
        let folder = backup.contents().parent().unwrap().to_owned();
        let record = folder.join("record.json");
        let copy = |from: &Path, to: &Path| {
            for (name, bytes) in tree(from) {
                match bytes {
                    Some(bytes) => write(&to.join(name), &bytes),
                    None => fs::create_dir_all(to.join(name)).unwrap(),
                }
            }
        };
        let listed = match change {
            "file among the backups" => {
                write(&base.join("backups/notes.txt"), b"mine");
                true
            }
            "renamed backup" => {
                fs::rename(&folder, folder.with_file_name("keep this")).unwrap();
                false
            }
            "copied backup" => {
                copy(&folder, &folder.with_file_name("copy"));
                true
            }
            "no record" => {
                fs::remove_file(record).unwrap();
                false
            }
            "changed record" => {
                fs::write(record, b"{}").unwrap();
                false
            }
            "file in the store" => {
                write(&base.join("notes.txt"), b"mine");
                true
            }
            "file among the sets" => {
                write(&base.join("sets/notes.txt"), b"mine");
                true
            }
            "copied set" => {
                copy(&base.join("sets/larp"), &base.join("sets/larp (copy)"));
                true
            }
            _ => {
                fs::write(base.join("played/shared/larp"), b"{}").unwrap();
                true
            }
        };
        let left = tree(&base);
        store.check().unwrap();
        let inventory = store.inspect().unwrap();
        assert_eq!(inventory.backups.contains(&backup), listed, "{change}");
        assert_eq!(inventory.stored, [String::new()], "{change}");
        drop(store.before(&build(), false).unwrap());
        store.backup(&build(), Kind::Manual).unwrap().unwrap();
        let after = tree(&base);
        for (name, bytes) in left {
            assert_eq!(after.get(&name), Some(&bytes), "{change}: {name:?}");
        }
    }
}

#[test]
fn a_damaged_backup_makes_room_without_losing_a_byte_or_a_sound_one() {
    let drive = Drive::new();
    seed(&drive.shared());
    let store = saves(&mut drive.open());
    let mut written = Vec::new();
    for number in 1..=5 {
        fs::write(drive.shared().join("settings.ini"), [number]).unwrap();
        written.insert(0, store.backup(&build(), Kind::Manual).unwrap().unwrap());
    }
    // Not the oldest: a sound older backup must not go in its place.
    let damaged = written.remove(2);
    fs::write(damaged.contents().join("settings.ini"), b"broken").unwrap();
    let bytes = tree(&damaged.contents());
    fs::write(drive.shared().join("settings.ini"), b"now").unwrap();
    let session = store.before(&build(), true).unwrap();
    session.started().unwrap();
    drop(session);
    let rows = store.list().unwrap();
    assert_eq!(rows[0].kind, Kind::BeforeVersion);
    assert_eq!(rows[1..], written);
    let name = damaged.contents();
    let name = name.parent().unwrap().file_name().unwrap();
    let base = drive.folders.data.join("save-store").join(TITLE);
    assert_eq!(
        tree(&base.join("set-aside").join(name).join("files")),
        bytes
    );
    store.restore(&written[3]).unwrap();
    assert_eq!(fs::read(drive.shared().join("settings.ini")).unwrap(), [1]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_backup_nobody_can_read_or_move_holds_back_no_restore_and_no_start() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let allow = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    for change in [
        "unreadable file",
        "unreadable record",
        "read-only folder",
        "linked folder for damaged ones",
    ] {
        let drive = Drive::new();
        seed(&drive.shared());
        let store = saves(&mut drive.open());
        let mut written = Vec::new();
        for number in 1..=5 {
            fs::write(drive.shared().join("settings.ini"), [number]).unwrap();
            written.insert(0, store.backup(&build(), Kind::Manual).unwrap().unwrap());
        }
        let base = drive.folders.data.join("save-store").join(TITLE);
        let folder = written[4].contents().parent().unwrap().to_owned();
        let outside = drive.game.with_file_name("elsewhere");
        fs::create_dir_all(&outside).unwrap();
        let locked = match change {
            "unreadable file" => written[4].contents().join("settings.ini"),
            "unreadable record" => folder.join("record.json"),
            "read-only folder" => folder.clone(),
            _ => {
                symlink(&outside, base.join("set-aside")).unwrap();
                let file = written[4].contents().join("settings.ini");
                fs::write(&file, b"broken").unwrap();
                file
            }
        };
        let left = tree(&folder);
        match change {
            "unreadable file" | "unreadable record" => allow(&locked, 0o000),
            "read-only folder" => allow(&locked, 0o555),
            _ => {}
        }
        store.check().unwrap();
        let result = store.restore(&written[1]);
        assert!(result.is_ok(), "{change}: {result:?}");
        assert_eq!(fs::read(drive.shared().join("settings.ini")).unwrap(), [4]);
        store.check().unwrap();
        drop(store.before(&build(), false).unwrap());
        let rows = store.list().unwrap();
        assert_eq!(rows[0].kind, Kind::BeforeVersion, "{change}");
        assert_eq!(rows[1].kind, Kind::Safety, "{change}");
        assert_eq!(rows[2..5], written[..3], "{change}");
        assert!(!rows.contains(&written[3]), "{change}");
        allow(&locked, 0o700);
        assert_eq!(tree(&folder), left, "{change}");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "{change}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn an_unreadable_version_record_or_other_set_never_stops_a_start() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    let drive = Drive::new();
    seed(&drive.shared());
    let store = saves(&mut drive.open());
    store.separate().unwrap();
    store.before(&build(), false).unwrap().started().unwrap();
    let base = drive.folders.data.join("save-store").join(TITLE);
    let lock = |path: &Path| {
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    };
    lock(&base.join("sets/larp").join(TITLE).join("settings.ini"));
    write(&base.join(OsStr::from_bytes(b"caf\xe9")), b"mine");
    let inventory = store.inspect().unwrap();
    assert_eq!(inventory.stored, [String::new()]);
    assert_eq!(inventory.backups.len(), 1);
    let record = base.join("played/shared/larp");
    lock(&record);
    let session = store.before(&build(), false).unwrap();
    session.started().unwrap();
    drop(session);
    fs::read(record).unwrap();
    assert_eq!(store.list().unwrap(), inventory.backups);
}

#[test]
fn a_backup_put_back_by_hand_can_be_restored_before_the_next_one_retires_it() {
    let drive = Drive::new();
    seed(&drive.shared());
    let store = saves(&mut drive.open());
    let mut written = Vec::new();
    let mut make = |number: u8| {
        fs::write(drive.shared().join("settings.ini"), [number]).unwrap();
        written.push(store.backup(&build(), Kind::Manual).unwrap().unwrap());
        written.clone()
    };
    for number in 1..=4 {
        make(number);
    }
    let made = make(5);
    let mut out = Vec::new();
    for backup in &made[..2] {
        let folder = backup.contents().parent().unwrap().to_owned();
        let kept = drive
            .game
            .with_file_name(format!("kept-{}", backup.identity()));
        fs::rename(&folder, &kept).unwrap();
        out.push((folder, kept));
    }
    make(6);
    let made = make(7);
    for (folder, kept) in out {
        fs::rename(kept, folder).unwrap();
    }
    store.check().unwrap();
    assert_eq!(store.inspect().unwrap().backups.len(), 7);
    store.restore(&made[0]).unwrap();
    assert_eq!(fs::read(drive.shared().join("settings.ini")).unwrap(), [1]);
    let rows = store.list().unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0].kind, Kind::Safety);
    assert_eq!(rows[4], made[0]);
}

#[test]
fn starts_that_fail_never_push_older_backups_out() {
    let drive = Drive::new();
    seed(&drive.shared());
    let store = saves(&mut drive.open());
    let mut written = Vec::new();
    for number in 1..=4 {
        fs::write(drive.shared().join("settings.ini"), [number]).unwrap();
        written.insert(0, store.backup(&build(), Kind::Manual).unwrap().unwrap());
    }
    for _ in 0..6 {
        drop(store.before(&build(), true).unwrap());
    }
    let rows = store.list().unwrap();
    assert_eq!(rows[0].kind, Kind::BeforeVersion);
    assert_eq!(rows[1..], written);
    // Saves that changed since then are copied again.
    fs::write(drive.shared().join("settings.ini"), b"later").unwrap();
    drop(store.before(&build(), true).unwrap());
    let rows = store.list().unwrap();
    assert_eq!(
        fs::read(rows[0].contents().join("settings.ini")).unwrap(),
        b"later"
    );
    // A copy of the same bytes for another version, or of another set, is no copy of these.
    let next = Build::official("r3");
    drop(store.before(&next, true).unwrap());
    assert_eq!(store.list().unwrap()[0].build, next);
    let own = store.separate().unwrap();
    assert_eq!(tree(&own.title()), tree(&drive.shared()));
    drop(own.before(&next, true).unwrap());
    assert!(own.list().unwrap()[0].private);
}

#[test]
fn a_file_a_person_put_into_an_old_backup_outlives_it() {
    let drive = Drive::new();
    seed(&drive.shared());
    let store = saves(&mut drive.open());
    let mut written = Vec::new();
    for _ in 0..5 {
        written.insert(0, store.backup(&build(), Kind::Manual).unwrap().unwrap());
    }
    let folder = written[4].contents().parent().unwrap().to_owned();
    write(&folder.join("notes.txt"), b"mine");
    let left = tree(&folder);
    let name = folder.file_name().unwrap().to_str().unwrap();
    let aside = folder.parent().unwrap().with_file_name("set-aside");
    let taken = aside.join(name).join("earlier");
    write(&taken, b"kept");
    let newest = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let rows = store.list().unwrap();
    assert_eq!(rows[0], newest);
    assert_eq!(rows[1..], written[..4]);
    assert_eq!(tree(&aside.join(format!("2-{name}"))), left);
    assert_eq!(fs::read(taken).unwrap(), b"kept");
}

#[test]
fn game_operation_and_instance_claims_exclude_each_other() {
    let drive = Drive::new();
    seed(&drive.shared());
    let mut state = drive.open();
    let store = saves(&mut state);
    let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(drive.folders.data.join("game.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let before = tree(&drive.folders.data);
    assert!(matches!(store.separate(), Err(Error::Busy)));
    assert!(matches!(store.restore(&backup), Err(Error::Busy)));
    assert!(matches!(
        store.backup(&build(), Kind::Manual),
        Err(Error::Busy)
    ));
    let mut other = drive.folders.clone();
    other.config = other.config.with_file_name("second");
    State::open(other).unwrap_err();
    assert_eq!(tree(&drive.folders.data), before);
    drop(lock);
    let session = store.before(&build(), true).unwrap();
    assert!(matches!(store.restore(&backup), Err(Error::Busy)));
    drop(session);
    let lock = drive.folders.data.join("game.lock");
    fs::remove_file(&lock).unwrap();
    fs::create_dir_all(lock).unwrap();
    let before = tree(&drive.folders.data);
    store.backup(&build(), Kind::AfterGame).unwrap_err();
    assert_eq!(tree(&drive.folders.data), before);
}

#[cfg(unix)]
#[test]
fn links_aliases_and_special_entries_are_not_progress() {
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    let drive = Drive::new();
    seed(&drive.shared());
    let store = saves(&mut drive.open());
    let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let outside = drive.game.join("untouched");
    fs::write(&outside, b"outside").unwrap();
    let entry = drive.shared().join("storage/bad");
    for kind in ["link", "alias", "socket"] {
        match kind {
            "link" => symlink(&outside, &entry).unwrap(),
            "alias" => fs::hard_link(&outside, &entry).unwrap(),
            _ => drop(UnixListener::bind(&entry).unwrap()),
        }
        assert!(matches!(
            store.backup(&build(), Kind::Manual),
            Err(Error::Unsafe)
        ));
        assert!(matches!(store.before(&build(), true), Err(Error::Unsafe)));
        store.separate().unwrap_err();
        store.restore(&backup).unwrap_err();
        assert_eq!(fs::read(&outside).unwrap(), b"outside");
        fs::remove_file(&entry).unwrap();
        assert_eq!(store.list().unwrap(), std::slice::from_ref(&backup));
    }
    let real = drive.folders.data.join("original");
    fs::rename(store.root(), &real).unwrap();
    symlink(&real, store.root()).unwrap();
    let before = tree(&real);
    store.restore(&backup).unwrap_err();
    assert_eq!(tree(&real), before);
}

#[test]
fn old_receipts_cannot_cross_drives_or_target_a_new_title() {
    let drive = Drive::new();
    let other = Drive::new();
    seed(&drive.shared());
    seed(&other.shared());
    let original = saves(&mut drive.open());
    let backup = original.backup(&build(), Kind::Manual).unwrap().unwrap();
    let second = saves(&mut other.open());
    let before = tree(&other.shared());
    assert!(matches!(second.restore(&backup), Err(Error::Changed)));
    assert_eq!(tree(&other.shared()), before);
    fs::write(drive.game.join(CONFIG_FILE), b"<Game/>").unwrap();
    assert!(matches!(original.restore(&backup), Err(Error::Changed)));
    assert!(!original.root().join("00000000").try_exists().unwrap());
}

#[test]
fn failed_copy_and_unreadable_recovery_preserve_original_and_receipts() {
    let drive = Drive::new();
    seed(&drive.shared());
    let store = saves(&mut drive.open());
    let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let base = drive.folders.data.join("save-store").join(TITLE);
    let fault = base.join("writing");
    fs::write(&fault, b"occupied").unwrap();
    let before = tree(&drive.folders.data);
    store.backup(&build(), Kind::Manual).unwrap_err();
    store.separate().unwrap_err();
    store.restore(&backup).unwrap_err();
    assert_eq!(tree(&drive.folders.data), before);
    fs::remove_file(fault).unwrap();
    store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let journal = base.join("switch-damaged/switch.json");
    write(&journal, br#"{"set":"../../outside"}"#);
    let before = tree(&drive.folders.data);
    drop(store);
    for _ in 0..2 {
        let reopened = saves(&mut drive.open());
        reopened.inspect().unwrap_err();
        reopened.check().unwrap_err();
        assert_eq!(tree(&drive.folders.data), before);
    }
}

#[cfg(unix)]
#[test]
fn working_links_and_replaced_claims_never_authorize_cleanup() {
    use std::os::unix::fs::symlink;

    let drive = Drive::new();
    seed(&drive.shared());
    let store = saves(&mut drive.open());
    let backup = store.backup(&build(), Kind::Manual).unwrap().unwrap();
    let base = drive.folders.data.join("save-store").join(TITLE);
    let outside = tree(&drive.game);
    for leaf in [
        "writing",
        "staging",
        "finished",
        "retired",
        "switch-damaged",
    ] {
        let work = base.join(leaf);
        symlink(&drive.game, &work).unwrap();
        store.restore(&backup).unwrap_err();
        assert_eq!(fs::read_link(&work).unwrap(), drive.game);
        assert_eq!(tree(&drive.game), outside);
        fs::remove_file(work).unwrap();
    }
    let lock = drive.folders.data.join("instance.lock");
    fs::rename(&lock, lock.with_extension("held")).unwrap();
    fs::write(lock, b"new instance").unwrap();
    let before = tree(&drive.folders.data);
    store.backup(&build(), Kind::AfterGame).unwrap_err();
    assert_eq!(tree(&drive.folders.data), before);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started by sets::a_mount_roots_chosen_folder_imports_and_a_mount_inside_it_is_refused"]
fn mount_root_child() {
    use sixstar::engine::saves::{SetError, SourceProblem};

    let Some(mounted) = std::env::var_os("SIXSTAR_TEST_MOUNTED") else {
        return;
    };
    if std::env::var_os("SIXSTAR_TEST_MOUNT_CHILD").is_none() {
        return;
    }
    let mounted = PathBuf::from(mounted);
    let drive = Drive::new();
    let mut state = drive.open();
    let store = saves(&mut state);
    let set = store
        .import(&mounted, Some("Mounted"))
        .expect("a mount root imports as a folder");
    assert_eq!(
        tree(&set.contents()).get(Path::new("saves/slot")),
        Some(&Some(b"mounted".to_vec()))
    );
    let inner = mounted.join(TITLE);
    let elsewhere = tempfile::tempdir().unwrap();
    let status = std::process::Command::new("mount")
        .args([
            "--bind",
            elsewhere.path().to_str().expect("a mount source path"),
            inner.to_str().expect("a mount point path"),
        ])
        .status()
        .expect("mount inside the chosen folder");
    assert!(status.success());
    match store.import(&mounted, Some("Nested")) {
        Err(SetError::Source {
            problem: SourceProblem::OtherDrive,
            ..
        }) => {}
        other => panic!("expected a mount inside the chosen folder refused, got {other:?}"),
    }
}
