//! Whole titles on a drive of the test's own.

#![cfg(any(target_os = "linux", windows))]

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

impl Drive {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("drive");
        let resolved = fs::canonicalize(root.path()).expect("resolve drive");
        #[cfg(windows)]
        let resolved = without_verbatim(resolved);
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
    sixstar::engine::builds::remove(&data, "fast").unwrap();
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
        store.backup(&build(), Kind::Manual).unwrap_err();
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
