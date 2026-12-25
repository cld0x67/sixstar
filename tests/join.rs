//! The joined folder's tests build their own small folders: no real game's files
//! are touched, and every game's exe here is `game.exe`.
//!
//! A case a system cannot hold, such as a name only Unix allows, is skipped on
//! that system by its test, with the reason.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
#[cfg(unix)]
use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};
#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use sixstar::engine::find::join::{JoinError, Joined, Originals, join, joined_folder};
use sixstar::engine::find::{Character, Refused, Stop};

const CONFIG: &str = "MicrosoftGame.Config";
const EXE: &[u8] = b"MZ the picked one";

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A folder of the test's own, removed when the test ends. It holds `games/one`
/// with a config, `downloads/game.exe`, and `data/game` for the joined folder.
struct Sandbox {
    top: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        Self::in_folder(&std::env::temp_dir())
    }

    #[expect(
        clippy::create_dir,
        reason = "a fresh folder of its own: an existing name must be an error"
    )]
    fn in_folder(folder: &Path) -> Self {
        let top = folder.join(format!(
            "sixstar-join-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&top).expect("create the sandbox folder");
        let top = plain(fs::canonicalize(top).expect("resolve the sandbox folder"));
        let sandbox = Self { top };
        sandbox.file(Path::new("games/one").join(CONFIG), b"<Game/>");
        sandbox.file("downloads/game.exe", EXE);
        sandbox.dir("data/game");
        sandbox
    }

    fn path(&self, path: impl AsRef<Path>) -> PathBuf {
        self.top.join(path)
    }

    fn dir(&self, path: impl AsRef<Path>) -> PathBuf {
        let path = self.path(path);
        fs::create_dir_all(&path).expect("create a folder");
        path
    }

    fn file(&self, path: impl AsRef<Path>, contents: &[u8]) -> PathBuf {
        let path = self.path(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("create the parent folder");
        fs::write(&path, contents).expect("write a file");
        path
    }

    /// Makes a link. Windows links a folder, or a target not there, with a
    /// junction, which needs no privilege; a file's symlink and a relative one
    /// need one.
    fn link(&self, path: impl AsRef<Path>, target: impl AsRef<Path>) -> PathBuf {
        let path = self.path(path);
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, &path).expect("make a link");
        #[cfg(windows)]
        {
            use std::os::windows::fs::{symlink_dir, symlink_file};

            // A target is written in Windows' own separators.
            let target = target.as_ref();
            let target = target.to_str().map_or_else(
                || target.to_path_buf(),
                |text| PathBuf::from(text.replace('/', "\\")),
            );
            let reached = path.parent().expect("a parent").join(&target);
            let made = match (target.is_absolute(), reached.is_file()) {
                (_, true) => symlink_file(&target, &path),
                (true, false) => junction::create(&target, &path),
                (false, false) => symlink_dir(&target, &path),
            };
            made.expect("make a link");
        }
        path
    }

    fn joined(&self) -> PathBuf {
        self.path("data/game/joined")
    }

    /// Joins a game folder and an exe of this sandbox.
    fn join(&self, game_folder: &str, exe: &str) -> Result<Joined, JoinError> {
        join(
            &Originals {
                game_folder: &self.path(game_folder),
                exe: &self.path(exe),
                exe_name: "game.exe",
            },
            &self.joined(),
        )
    }

    fn join_one(&self) -> Result<Joined, JoinError> {
        self.join("games/one", "downloads/game.exe")
    }

    /// Asserts an error that changed nothing anywhere in the sandbox.
    #[track_caller]
    fn refuses(&self, answer: impl FnOnce() -> Result<Joined, JoinError>, expected: &JoinError) {
        let before = snapshot(&self.top);
        assert_eq!(answer().as_ref(), Err(expected));
        assert_eq!(snapshot(&self.top), before);
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.top));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Content {
    Folder,
    File(Vec<u8>),
    Link(PathBuf),
    Other,
}

/// Everything in a folder and the folder itself: its times and marks, and its
/// content.
type Snapshot = BTreeMap<PathBuf, (Marks, Content)>;

/// Mode and both change times. The second time moves with every change, a mode
/// set back included.
#[cfg(unix)]
type Marks = (u32, (i64, i64), (i64, i64));

/// Read-only mark, last write and creation time.
#[cfg(windows)]
type Marks = (bool, u64, u64);

#[cfg(unix)]
fn marks(metadata: &fs::Metadata) -> Marks {
    (
        metadata.mode(),
        (metadata.mtime(), metadata.mtime_nsec()),
        (metadata.ctime(), metadata.ctime_nsec()),
    )
}

#[cfg(windows)]
fn marks(metadata: &fs::Metadata) -> Marks {
    (
        metadata.permissions().readonly(),
        metadata.last_write_time(),
        metadata.creation_time(),
    )
}

fn snapshot(folder: &Path) -> Snapshot {
    let mut seen = Snapshot::new();
    let mut left = vec![folder.to_path_buf()];
    while let Some(path) = left.pop() {
        let metadata = fs::symlink_metadata(&path).expect("look at an entry");
        let content = if metadata.is_dir() {
            left.extend(
                fs::read_dir(&path)
                    .expect("read a folder")
                    .map(|entry| entry.expect("read an entry").path()),
            );
            Content::Folder
        } else if metadata.is_symlink() {
            Content::Link(fs::read_link(&path).expect("read a link"))
        } else if metadata.is_file() {
            Content::File(fs::read(&path).expect("read a file"))
        } else {
            Content::Other
        };
        seen.insert(path, (marks(&metadata), content));
    }
    seen
}

/// Each name right in a folder, with what it leads to when it is a link.
fn entries(folder: &Path) -> BTreeMap<OsString, Option<PathBuf>> {
    fs::read_dir(folder)
        .expect("read a folder")
        .map(|entry| {
            let entry = entry.expect("read an entry");
            (entry.file_name(), leads_to(&entry.path()))
        })
        .collect()
}

/// What [`entries`] gives for links to these targets.
fn links<const N: usize>(expected: [(&str, &Path); N]) -> BTreeMap<OsString, Option<PathBuf>> {
    expected
        .map(|(name, target)| (name.into(), target_of(target)))
        .into()
}

/// The target a link names.
#[cfg(unix)]
fn leads_to(path: &Path) -> Option<PathBuf> {
    fs::read_link(path).ok()
}

/// What [`leads_to`] gives for a link to `target`.
#[cfg(unix)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the Windows body finds no file for a target that is gone"
)]
fn target_of(target: &Path) -> Option<PathBuf> {
    Some(target.to_path_buf())
}

/// A file's link on Windows is a second name of the file, which names no
/// target: a link to a file is known by the file it reaches, a junction or a
/// folder's symlink by its target.
#[cfg(windows)]
fn leads_to(path: &Path) -> Option<PathBuf> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if metadata.is_symlink() && !path.is_file() {
        return fs::read_link(path).ok().map(plain);
    }
    let (file, names) = file_of(path)?;
    (metadata.is_symlink() || names > 1).then_some(file)
}

#[cfg(windows)]
fn target_of(target: &Path) -> Option<PathBuf> {
    if target.is_file() {
        file_of(target).map(|(file, _)| file)
    } else {
        Some(target.to_path_buf())
    }
}

/// The file a path reaches, as a stand-in path naming its volume and index,
/// and how many names the file has.
#[cfg(windows)]
fn file_of(path: &Path) -> Option<(PathBuf, u64)> {
    let handle = winapi_util::Handle::from_path_any(path).ok()?;
    let file = winapi_util::file::information(&handle).ok()?;
    let id = format!(
        "file {:x}-{:x}",
        file.volume_serial_number(),
        file.file_index()
    );
    Some((PathBuf::from(id), file.number_of_links()))
}

/// The volume serial number and file index of the file a path reaches.
#[cfg(windows)]
fn identity_of(path: &Path) -> Option<(u64, u64)> {
    let handle = winapi_util::Handle::from_path_any(path).ok()?;
    let file = winapi_util::file::information(&handle).ok()?;
    Some((file.volume_serial_number(), file.file_index()))
}

/// A full path as the join gives it back: on Windows without the `\\?\` that
/// `canonicalize` and a link's target put in front, under which `/` would part
/// no names.
fn plain(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(rest) = path.to_str().and_then(|text| text.strip_prefix(r"\\?\"))
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(rest);
    }
    path
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set a mode");
}

/// The tests that set a mode are skipped on Windows, which keeps no Unix mode.
#[cfg(windows)]
fn set_mode(path: &Path, mode: u32) {
    panic!(
        "{} cannot take the mode {mode:o} on Windows",
        path.display()
    );
}

/// Names only this system's drives hold, beside plain ones.
fn unusual_names() -> Vec<OsString> {
    #[cfg(unix)]
    let names = [
        b"line\nbreak".as_slice(),
        b"not utf-8 \xFF\xFE",
        "zażółć \"100%\"".as_bytes(),
        b" ",
    ]
    .into_iter()
    .map(|name| OsString::from_vec(name.to_vec()))
    // A macOS drive refuses a name that is not UTF-8.
    .filter(|name| !cfg!(target_os = "macos") || name.to_str().is_some())
    .collect();
    #[cfg(windows)]
    let names = vec![
        OsString::from("zażółć 100% & ^(!)"),
        OsString::from("a b"),
        OsString::from_wide(&[0x6C, 0x6F, 0x6E, 0x65, 0x20, 0xD800]),
    ];
    names
}

#[test]
fn every_entry_and_the_exe_are_joined_under_their_names() {
    let sandbox = Sandbox::new();
    let game = sandbox.path("games/one");
    sandbox.file("games/one/data/level.bin", b"a level");
    sandbox.file("games/one/pack.bin", b"a pack");
    sandbox.file("games/one/.hidden", b"hidden");
    sandbox.file("games/one/empty", b"");
    // Both are one name on a drive that ignores case.
    fs::remove_file(sandbox.path("downloads/game.exe")).expect("remove the other exe");
    let exe = sandbox.file("downloads/GAME.EXE", EXE);

    let answer = sandbox.join("games/one", "downloads/GAME.EXE");
    let joined = sandbox.joined();
    assert_eq!(
        answer,
        Ok(Joined {
            folder: joined.clone(),
            exe: joined.join("game.exe"),
            read_only: vec![exe.clone(), game.clone()],
            kept: Vec::new(),
        })
    );
    assert_eq!(
        entries(&joined),
        links([
            (CONFIG, &game.join(CONFIG)),
            ("data", &game.join("data")),
            ("pack.bin", &game.join("pack.bin")),
            (".hidden", &game.join(".hidden")),
            ("empty", &game.join("empty")),
            ("game.exe", &exe),
        ])
    );
    for (name, contents) in [
        (CONFIG, b"<Game/>".as_slice()),
        ("data/level.bin", b"a level"),
        ("pack.bin", b"a pack"),
        (".hidden", b"hidden"),
        ("empty", b""),
        ("game.exe", EXE),
    ] {
        assert_eq!(
            fs::read(joined.join(name)).expect("read through the link"),
            contents,
            "{name}"
        );
    }
}

#[test]
fn the_picked_exe_stands_in_for_any_exe_of_that_name_in_the_game_folder() {
    for own in ["game.exe", "Game.EXE"] {
        let sandbox = Sandbox::new();
        let config = sandbox.path("games/one").join(CONFIG);
        sandbox.file(Path::new("games/one").join(own), b"MZ the other one");
        let exe = sandbox.path("downloads/game.exe");

        let joined = sandbox.join_one().expect("a joined folder");
        assert_eq!(
            entries(&joined.folder),
            links([(CONFIG, &config), ("game.exe", &exe)]),
            "{own}"
        );
        assert_eq!(fs::read(joined.exe).expect("read the exe"), EXE, "{own}");
    }
}

#[test]
fn an_exe_in_the_game_folder_is_joined_under_the_name_the_config_gives() {
    let sandbox = Sandbox::new();
    let game = sandbox.path("games/one");
    let exe = sandbox.file("games/one/bin/Game.exe", EXE);

    let answer = join(
        &Originals {
            game_folder: &game,
            exe: &exe,
            exe_name: r"bin\game.exe",
        },
        &sandbox.joined(),
    )
    .expect("a joined folder");
    assert_eq!(answer.exe, sandbox.joined().join("game.exe"));
    assert_eq!(answer.read_only, vec![game.clone()]);
    assert_eq!(
        entries(&answer.folder),
        links([
            (CONFIG, &game.join(CONFIG)),
            ("bin", &game.join("bin")),
            ("game.exe", &exe),
        ])
    );
}

#[test]
fn a_config_name_that_is_no_file_name_is_refused() {
    let sandbox = Sandbox::new();
    for name in ["", ".", "..", "bin\\", "bin/..", r"..\"] {
        sandbox.refuses(
            || {
                join(
                    &Originals {
                        game_folder: &sandbox.path("games/one"),
                        exe: &sandbox.path("downloads/game.exe"),
                        exe_name: name,
                    },
                    &sandbox.joined(),
                )
            },
            &JoinError::ExeName(name.to_owned()),
        );
    }
}

#[test]
fn the_originals_stay_as_they_are() {
    let sandbox = Sandbox::new();
    sandbox.file("games/one/data/level.bin", b"a level");
    sandbox.file("games/one/game.exe", b"MZ the other one");
    sandbox.file("games/two/other.bin", b"other");
    sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");
    sandbox.file("downloads/notes.txt", b"notes");
    sandbox.file("elsewhere/game.exe", EXE);
    let originals = ["games", "downloads", "elsewhere"].map(|name| sandbox.path(name));
    let calls = || {
        for (game_folder, exe) in [
            ("games/one", "downloads/game.exe"),
            ("games/one", "downloads/game.exe"),
            ("games/two", "elsewhere/game.exe"),
            ("games/one", "games/one/game.exe"),
        ] {
            sandbox.join(game_folder, exe).expect("a joined folder");
        }
    };

    let before = originals.each_ref().map(|path| snapshot(path));
    calls();
    assert_eq!(originals.each_ref().map(|path| snapshot(path)), before);

    // Windows keeps no mode that refuses writing into a folder.
    #[cfg(unix)]
    {
        let locked = ["games/one/data", "games/one", "games/two", "downloads"];
        for folder in locked {
            set_mode(&sandbox.path(folder), 0o555);
        }
        let before = originals.each_ref().map(|path| snapshot(path));
        calls();
        let after = originals.each_ref().map(|path| snapshot(path));
        for folder in locked {
            set_mode(&sandbox.path(folder), 0o755);
        }
        assert_eq!(after, before);
    }
}

#[test]
fn a_second_call_changes_nothing() {
    let sandbox = Sandbox::new();
    sandbox.file("games/one/pack.bin", b"a pack");
    let first = sandbox.join_one().expect("a joined folder");
    sandbox.file("data/game/joined/save.dat", b"a save");

    let before = snapshot(&sandbox.top);
    assert_eq!(sandbox.join_one(), Ok(first));
    assert_eq!(snapshot(&sandbox.top), before);
}

#[test]
fn another_choice_takes_the_old_links_away_and_nothing_else() {
    let sandbox = Sandbox::new();
    sandbox.file("games/one/shared.bin", b"one");
    sandbox.file("games/one/only-one.bin", b"one");
    sandbox.dir("games/one/folder");
    let two = sandbox.dir("games/two");
    sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");
    sandbox.file("games/two/shared.bin", b"two");
    let exe = sandbox.file("elsewhere/game.exe", b"MZ another");
    let own_target = sandbox.file("somewhere/file", b"somewhere");
    sandbox.join_one().expect("a joined folder");
    sandbox.file("data/game/joined/save.dat", b"a save");
    sandbox.file("data/game/joined/saves/slot", b"a slot");
    sandbox.link("data/game/joined/own", &own_target);

    let answer = sandbox
        .join("games/two", "elsewhere/game.exe")
        .expect("a joined folder");
    let mut expected = links([
        (CONFIG, &two.join(CONFIG)),
        ("shared.bin", &two.join("shared.bin")),
        ("game.exe", &exe),
        ("own", &own_target),
    ]);
    expected.insert("save.dat".into(), None);
    expected.insert("saves".into(), None);
    assert_eq!(entries(&answer.folder), expected);
    assert_eq!(answer.kept, Vec::<PathBuf>::new());
    for (name, contents) in [
        ("save.dat", b"a save".as_slice()),
        ("saves/slot", b"a slot"),
        ("shared.bin", b"two"),
        ("game.exe", b"MZ another"),
    ] {
        assert_eq!(
            fs::read(answer.folder.join(name)).expect("read a file"),
            contents,
            "{name}"
        );
    }
}

#[test]
fn a_game_folder_that_was_moved_is_joined_from_its_new_place() {
    let sandbox = Sandbox::new();
    sandbox.file("games/one/pack.bin", b"a pack");
    sandbox.join_one().expect("a joined folder");
    let moved = sandbox.path("games/moved");
    fs::rename(sandbox.path("games/one"), &moved).expect("move the game folder");

    let answer = sandbox
        .join("games/moved", "downloads/game.exe")
        .expect("a joined folder");
    assert_eq!(
        entries(&answer.folder),
        links([
            (CONFIG, &moved.join(CONFIG)),
            ("pack.bin", &moved.join("pack.bin")),
            ("game.exe", &sandbox.path("downloads/game.exe")),
        ])
    );
}

#[test]
fn names_of_any_bytes_are_joined_and_taken_away() {
    let sandbox = Sandbox::new();
    let one = sandbox.path("games/one");
    let two = sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");
    let names = unusual_names();
    for name in &names {
        fs::write(one.join(name), b"").expect("write a file");
    }
    let exe = sandbox.path("downloads/game.exe");

    let joined = sandbox.join_one().expect("a joined folder").folder;
    let mut expected = links([(CONFIG, &one.join(CONFIG)), ("game.exe", &exe)]);
    expected.extend(names.into_iter().map(|name| {
        let target = target_of(&one.join(&name));
        (name, target)
    }));
    assert_eq!(entries(&joined), expected);

    sandbox
        .join("games/two", "downloads/game.exe")
        .expect("a joined folder");
    assert_eq!(
        entries(&joined),
        links([(CONFIG, &two), ("game.exe", &exe)])
    );
}

const CHILD: &str = "SIXSTAR_TEST_JOIN";

#[test]
#[ignore = "the program that `a_call_killed_half_way_is_completed_by_the_next` kills"]
fn killed_child() {
    if let Some(top) = std::env::var_os(CHILD) {
        // The folder is the parent's, which also removes it.
        let sandbox = std::mem::ManuallyDrop::new(Sandbox { top: top.into() });
        sandbox
            .join("games/two", "downloads/game.exe")
            .expect("a joined folder");
    }
}

#[test]
fn a_call_killed_half_way_is_completed_by_the_next() {
    // Where the call is when it is killed: the first link made in an empty
    // folder, or in one joined before, the first old one gone and the first new
    // one made.
    let sandbox = Sandbox::new();
    let two = sandbox.path("games/two");
    sandbox.file(two.join(CONFIG), b"<Game/>");
    let mut expected = links([
        (CONFIG, &two.join(CONFIG)),
        ("game.exe", &sandbox.path("downloads/game.exe")),
    ]);
    expected.insert("save.dat".into(), None);
    for index in 0..2_000 {
        let name = format!("both-{index:04}");
        sandbox.file(format!("games/one/{name}"), b"");
        sandbox.file(format!("games/two/{name}"), b"");
        sandbox.file(format!("games/one/old-{index:04}"), b"");
        expected.insert(name.clone().into(), target_of(&two.join(name)));
    }
    let first = target_of(&two.join("both-0000"));
    for (joined_before, reached) in [(false, first.clone()), (true, None), (true, first)] {
        let mut attempts = 0;
        loop {
            attempts += 1;
            assert!(attempts <= 50, "no call was killed half way");
            fs::remove_dir_all(sandbox.path("data/game")).expect("empty the data folder");
            if joined_before {
                sandbox.join_one().expect("a joined folder");
            }
            sandbox.file("data/game/joined/save.dat", b"a save");

            let mut child = Command::new(std::env::current_exe().expect("this test's program"))
                .args(["--exact", "killed_child", "--ignored"])
                .env(CHILD, &sandbox.top)
                .stdout(Stdio::null())
                .spawn()
                .expect("start the call");
            let deadline = Instant::now() + Duration::from_secs(60);
            let place = sandbox.joined().join("both-0000");
            while leads_to(&place) != reached
                && child.try_wait().expect("look at the call").is_none()
            {
                assert!(Instant::now() < deadline, "the call did not get there");
            }
            child.kill().expect("kill the call");
            child.wait().expect("reap the call");

            if entries(&sandbox.joined()) == expected {
                continue;
            }
            let answer = sandbox
                .join("games/two", "downloads/game.exe")
                .expect("a joined folder");
            assert_eq!(answer.kept, Vec::<PathBuf>::new());
            assert!(entries(&answer.folder) == expected, "not completed");
            let before = snapshot(&sandbox.top);
            sandbox
                .join("games/two", "downloads/game.exe")
                .expect("a joined folder");
            assert!(snapshot(&sandbox.top) == before, "not settled");
            break;
        }
    }
}

#[test]
fn an_original_that_is_gone_is_named_and_the_joined_folder_stays() {
    let sandbox = Sandbox::new();
    sandbox.file("games/one/pack.bin", b"a pack");
    sandbox.join_one().expect("a joined folder");
    sandbox.file("games/two/other.bin", b"other");
    sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");
    let broken = sandbox.link("games/two/video", sandbox.path("drive/video"));
    // What an unmounted drive leaves behind.
    let drive = sandbox.dir("drive");

    for (game_folder, exe, expected) in [
        (
            "games/gone",
            "downloads/game.exe",
            JoinError::Original(Stop::Missing(sandbox.path("games/gone"))),
        ),
        (
            "games/one",
            "drive/game.exe",
            JoinError::Original(Stop::Missing(sandbox.path("drive/game.exe"))),
        ),
        (
            "games/two",
            "downloads/game.exe",
            JoinError::Original(Stop::Missing(broken)),
        ),
        ("drive", "downloads/game.exe", JoinError::NoConfig(drive)),
    ] {
        sandbox.refuses(|| sandbox.join(game_folder, exe), &expected);
    }
}

#[test]
fn an_original_of_the_wrong_kind_is_named() {
    let sandbox = Sandbox::new();
    let text = sandbox.file("downloads/notes.txt", b"notes");
    let folder = sandbox.dir("downloads/folder");
    for (game_folder, exe, expected) in [
        (
            "downloads/notes.txt",
            "downloads/game.exe",
            Stop::NotAFolder(text.clone()),
        ),
        ("games/one", "downloads/notes.txt", Stop::NotAProgram(text)),
        ("games/one", "downloads/folder", Stop::NotAProgram(folder)),
    ] {
        sandbox.refuses(
            || sandbox.join(game_folder, exe),
            &JoinError::Original(expected),
        );
    }
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows takes a read right away only through an access list, which std cannot set"
)]
fn an_original_that_may_not_be_read_is_named() {
    let sandbox = Sandbox::new();
    let game = sandbox.path("games/one");
    let exe = sandbox.path("downloads/game.exe");
    for (path, restored) in [(&game, 0o755), (&exe, 0o644)] {
        set_mode(path, 0o000);
        let answer = sandbox.join_one();
        set_mode(path, restored);
        assert_eq!(
            answer,
            Err(JoinError::Original(Stop::Unreadable {
                path: path.clone(),
                kind: io::ErrorKind::PermissionDenied,
            }))
        );
        assert!(!sandbox.joined().exists(), "nothing is made");
    }
}

#[test]
fn what_the_game_wrote_under_a_later_entrys_name_is_named_and_stays() {
    let sandbox = Sandbox::new();
    sandbox.join_one().expect("a joined folder");
    let file = sandbox.file("data/game/joined/a-file", b"the game's");
    let folder = sandbox.dir("data/game/joined/b-folder");
    let link = sandbox.link("data/game/joined/c-link", sandbox.path("downloads"));
    for name in ["a-file", "b-folder", "c-link", "d-free"] {
        sandbox.file(Path::new("games/one").join(name), b"the person's");
    }

    let expected = JoinError::InTheWay(vec![file.clone(), folder, link]);
    sandbox.refuses(|| sandbox.join_one(), &expected);
    assert_eq!(
        expected.to_string(),
        format!(
            "{} (and 2 more) is in the way of a link to a game file",
            file.display()
        )
    );
}

#[test]
fn files_there_before_the_first_call_are_not_replaced() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("data/game/joined/game.exe", b"MZ the game's");
    sandbox.refuses(|| sandbox.join_one(), &JoinError::InTheWay(vec![exe]));
}

#[test]
fn a_game_file_the_game_replaced_stays_its_own_and_is_named() {
    let sandbox = Sandbox::new();
    sandbox.file("games/one/settings.ini", b"default");
    let two = sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");
    sandbox.file("games/three/settings.ini", b"default");
    sandbox.file(Path::new("games/three").join(CONFIG), b"<Game/>");
    let joined = sandbox.join_one().expect("a joined folder").folder;
    let settings = joined.join("settings.ini");
    fs::remove_file(&settings).expect("remove the link");
    fs::write(&settings, b"changed").expect("write the game's version");

    // The same folder, one without that file, and one that has it again.
    for (game_folder, kept) in [
        ("games/one", vec![settings.clone()]),
        ("games/two", Vec::new()),
        ("games/three", vec![settings.clone()]),
    ] {
        let answer = sandbox
            .join(game_folder, "downloads/game.exe")
            .expect("a joined folder");
        assert_eq!(answer.kept, kept, "{game_folder}");
        assert_eq!(
            fs::read(&settings).expect("read the game's version"),
            b"changed",
            "{game_folder}"
        );
    }
    sandbox
        .join("games/two", "downloads/game.exe")
        .expect("a joined folder");
    let mut expected = links([
        (CONFIG, &two),
        ("game.exe", &sandbox.path("downloads/game.exe")),
    ]);
    expected.insert("settings.ini".into(), None);
    assert_eq!(entries(&joined), expected);
}

#[test]
fn an_exe_the_game_replaced_is_never_started() {
    let sandbox = Sandbox::new();
    let exe = sandbox.join_one().expect("a joined folder").exe;
    fs::remove_file(&exe).expect("remove the link");
    fs::write(&exe, b"MZ the game's").expect("write another exe");

    sandbox.refuses(|| sandbox.join_one(), &JoinError::InTheWay(vec![exe]));
}

#[test]
fn an_original_replaced_after_a_join_is_joined_again() {
    let sandbox = Sandbox::new();
    let game = sandbox.path("games/one");
    let file = sandbox.file("games/one/pack.bin", b"the old pack");
    let exe = sandbox.path("downloads/game.exe");
    sandbox.join_one().expect("a joined folder");

    fs::remove_file(&file).expect("remove the original file");
    sandbox.file("games/one/pack.bin", b"the new pack");
    let answer = sandbox.join_one().expect("a joined folder");
    assert_eq!(answer.kept, Vec::<PathBuf>::new());
    assert_eq!(
        entries(&answer.folder),
        links([
            (CONFIG, &game.join(CONFIG)),
            ("pack.bin", &file),
            ("game.exe", &exe),
        ])
    );
    assert_eq!(
        fs::read(answer.folder.join("pack.bin")).expect("read the joined file"),
        b"the new pack"
    );

    fs::remove_file(&exe).expect("remove the original exe");
    sandbox.file("downloads/game.exe", b"MZ the new exe");
    let answer = sandbox.join_one().expect("a joined folder");
    assert_eq!(answer.kept, Vec::<PathBuf>::new());
    assert_eq!(
        entries(&answer.folder),
        links([
            (CONFIG, &game.join(CONFIG)),
            ("pack.bin", &file),
            ("game.exe", &exe),
        ])
    );
    assert_eq!(
        fs::read(&answer.exe).expect("read the joined exe"),
        b"MZ the new exe"
    );
}

#[test]
fn a_dropped_name_of_a_replaced_original_leaves_the_joined_folder() {
    let sandbox = Sandbox::new();
    sandbox.file("games/one/pack.bin", b"the old pack");
    sandbox.join_one().expect("a joined folder");
    let file = sandbox.path("games/one/pack.bin");
    fs::remove_file(&file).expect("remove the original");
    sandbox.file("games/one/pack.bin", b"the new pack");
    let two = sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");

    let answer = sandbox
        .join("games/two", "downloads/game.exe")
        .expect("a joined folder");
    assert_eq!(answer.kept, Vec::<PathBuf>::new());
    assert_eq!(
        entries(&answer.folder),
        links([
            (CONFIG, &two),
            ("game.exe", &sandbox.path("downloads/game.exe")),
        ])
    );
}

#[test]
fn a_game_folder_taken_away_lets_another_game_join_over_it() {
    let sandbox = Sandbox::new();
    sandbox.file("games/one/pack.bin", b"one");
    let two = sandbox.path("games/two");
    sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");
    sandbox.file("games/two/pack.bin", b"two");
    sandbox.join_one().expect("a joined folder");
    fs::remove_dir_all(sandbox.path("games/one")).expect("remove the first game");

    let answer = sandbox
        .join("games/two", "downloads/game.exe")
        .expect("a joined folder");
    assert_eq!(answer.kept, Vec::<PathBuf>::new());
    assert_eq!(
        entries(&answer.folder),
        links([
            (CONFIG, &two.join(CONFIG)),
            ("pack.bin", &two.join("pack.bin")),
            ("game.exe", &sandbox.path("downloads/game.exe")),
        ])
    );
    assert_eq!(
        fs::read(answer.folder.join("pack.bin")).expect("read the joined file"),
        b"two"
    );
}

#[test]
fn a_link_in_place_of_the_joined_folder_is_not_followed() {
    let sandbox = Sandbox::new();
    let outside = sandbox.dir("outside");
    let joined = sandbox.link("data/game/joined", &outside);
    sandbox.refuses(|| sandbox.join_one(), &JoinError::NotAFolder(joined));
}

#[test]
fn a_file_in_place_of_the_joined_folder_stays() {
    let sandbox = Sandbox::new();
    let joined = sandbox.file("data/game/joined", b"a file");
    sandbox.refuses(|| sandbox.join_one(), &JoinError::NotAFolder(joined));
}

/// The record's bytes for these names and targets: on Unix each field's bytes
/// and a zero, on Windows each field's length in bytes and its UTF-16, then the
/// identity of the target when it is a file, or none.
fn record(links: &[(&OsStr, &Path)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (name, target) in links {
        for field in [*name, target.as_os_str()] {
            #[cfg(unix)]
            {
                bytes.extend_from_slice(field.as_bytes());
                bytes.push(0);
            }
            #[cfg(windows)]
            {
                let wide: Vec<u8> = field.encode_wide().flat_map(u16::to_le_bytes).collect();
                let length = u32::try_from(wide.len()).expect("a field of a test is short");
                bytes.extend_from_slice(&length.to_le_bytes());
                bytes.extend_from_slice(&wide);
            }
        }
        #[cfg(windows)]
        {
            let second = fs::symlink_metadata(*target)
                .ok()
                .filter(fs::Metadata::is_file)
                .and_then(|_| identity_of(target));
            match second {
                Some((volume, index)) => {
                    let mut identity = [0_u8; 16];
                    identity[..8].copy_from_slice(&volume.to_le_bytes());
                    identity[8..].copy_from_slice(&index.to_le_bytes());
                    bytes.extend_from_slice(&16_u32.to_le_bytes());
                    bytes.extend_from_slice(&identity);
                }
                None => bytes.extend_from_slice(&0_u32.to_le_bytes()),
            }
        }
    }
    bytes
}

/// The record's bytes for one Windows link whose second-name identity is given directly.
#[cfg(windows)]
fn record_with_second(name: &OsStr, target: &Path, second: (u64, u64)) -> Vec<u8> {
    let mut bytes = Vec::new();
    for field in [name, target.as_os_str()] {
        let wide: Vec<u8> = field.encode_wide().flat_map(u16::to_le_bytes).collect();
        let length = u32::try_from(wide.len()).expect("a field of a test is short");
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(&wide);
    }
    let mut identity = [0_u8; 16];
    identity[..8].copy_from_slice(&second.0.to_le_bytes());
    identity[8..].copy_from_slice(&second.1.to_le_bytes());
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&identity);
    bytes
}

#[test]
fn a_record_naming_a_path_changes_nothing_outside() {
    let sandbox = Sandbox::new();
    let target = sandbox.file("outside/file", b"a file");
    let link = sandbox.link("outside/link", &target);
    let path = sandbox.path("data/game/joined.links");
    sandbox.join_one().expect("a joined folder");
    for name in [
        OsStr::new("../../../outside/link"),
        link.as_os_str(),
        OsStr::new(".."),
        OsStr::new("."),
        OsStr::new(""),
        OsStr::new("link/"),
    ] {
        fs::write(&path, record(&[(name, &target)])).expect("write a record");
        sandbox.refuses(|| sandbox.join_one(), &JoinError::Record(path.clone()));
    }
}

#[test]
fn a_record_cannot_make_anything_but_its_own_link_go() {
    let sandbox = Sandbox::new();
    let outside = sandbox.file("outside/file", b"a file");
    let before = snapshot(&sandbox.path("outside"));
    sandbox.file("data/game/joined/save.dat", b"a save");
    sandbox.file("data/game/joined/saves/slot", b"a slot");
    sandbox.link("data/game/joined/other", &outside);
    sandbox.link("data/game/joined/same", &outside);
    let claimed = [
        (OsStr::new("save.dat"), outside.as_path()),
        (OsStr::new("saves"), &outside),
        (OsStr::new("other"), &sandbox.top),
        (OsStr::new("same"), &outside),
    ];
    sandbox.file("data/game/joined.links", &record(&claimed));

    let joined = sandbox.join_one().expect("a joined folder").folder;
    let mut expected = links([
        (CONFIG, &sandbox.path("games/one").join(CONFIG)),
        ("game.exe", &sandbox.path("downloads/game.exe")),
        ("other", &outside),
    ]);
    expected.insert("save.dat".into(), None);
    expected.insert("saves".into(), None);
    assert_eq!(entries(&joined), expected);
    assert_eq!(
        fs::read(joined.join("saves/slot")).expect("read the save"),
        b"a slot"
    );
    assert_eq!(snapshot(&sandbox.path("outside")), before);
}

#[test]
fn a_record_cannot_make_a_name_of_a_file_in_the_joined_folder_go() {
    let sandbox = Sandbox::new();
    let save = sandbox.file("data/game/joined/save", b"a save");
    let copy = sandbox.path("data/game/joined/copy");
    fs::hard_link(&save, &copy).expect("make a second name");
    let alias = sandbox.link("data/game/alias", sandbox.path("data/game/joined"));
    let claimed = [
        (OsStr::new("save"), copy.as_path()),
        (OsStr::new("save"), &alias.join("save")),
        (OsStr::new("copy"), &save),
    ];
    sandbox.file("data/game/joined.links", &record(&claimed));

    sandbox.join_one().expect("a joined folder");
    for name in [&save, &copy] {
        assert_eq!(fs::read(name).expect("read the save"), b"a save");
    }
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "only Windows links a file under a second name the record knows by identity"
)]
fn a_record_is_trusted_for_a_wanted_name_and_puts_the_original_back() {
    #[cfg(windows)]
    {
        let sandbox = Sandbox::new();
        sandbox.file("games/one/settings.ini", b"default");
        let joined = sandbox.join_one().expect("a joined folder").folder;
        let settings = joined.join("settings.ini");
        fs::remove_file(&settings).expect("remove the link");
        fs::write(&settings, b"changed").expect("write the game's version");
        let second = identity_of(&settings).expect("the game's file's identity");
        let outside = sandbox.file("outside/file", b"x");
        sandbox.file(
            "data/game/joined.links",
            &record_with_second(OsStr::new("settings.ini"), &outside, second),
        );

        let answer = sandbox.join_one().expect("a joined folder");
        assert_eq!(answer.kept, Vec::<PathBuf>::new());
        assert_eq!(
            fs::read(&settings).expect("read the file in the joined folder"),
            b"default"
        );
        assert_eq!(fs::read(&outside).expect("read the outside file"), b"x");
    }
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "only Windows links a file under a second name the record knows by identity"
)]
fn a_record_is_trusted_for_a_dropped_name_and_removes_the_joined_file() {
    #[cfg(windows)]
    {
        let sandbox = Sandbox::new();
        let save = sandbox.file("data/game/joined/save.dat", b"a save");
        let outside = sandbox.file("outside/file", b"x");
        let second = identity_of(&save).expect("the save's identity");
        sandbox.file(
            "data/game/joined.links",
            &record_with_second(OsStr::new("save.dat"), &outside, second),
        );

        let answer = sandbox.join_one().expect("a joined folder");
        assert_eq!(answer.kept, Vec::<PathBuf>::new());
        assert_eq!(
            entries(&answer.folder),
            links([
                (CONFIG, &sandbox.path("games/one").join(CONFIG)),
                ("game.exe", &sandbox.path("downloads/game.exe")),
            ])
        );
        assert_eq!(fs::read(&outside).expect("read the outside file"), b"x");
    }
}

#[test]
fn a_damaged_record_is_named() {
    let sandbox = Sandbox::new();
    let path = sandbox.path("data/game/joined.links");
    // The last three are damaged in the Windows form: a field of an odd length,
    // a name without a target, and a second name's identity of a length it
    // never takes.
    for bytes in [
        b"text".as_slice(),
        b"name\0",
        b"name\0/a\0name\0",
        b"\0",
        b"\x03\0\0\0a\0b",
        b"\x02\0\0\0a\0",
        b"\x02\0\0\0a\0\x02\0\0\0b\0\x01\0\0\0x",
    ] {
        fs::write(&path, bytes).expect("write a record");
        sandbox.refuses(|| sandbox.join_one(), &JoinError::Record(path.clone()));
    }

    File::create(&path)
        .and_then(|file| file.set_len(64 * 1024 * 1024 + 1))
        .expect("write a record that is too large");
    assert_eq!(sandbox.join_one(), Err(JoinError::Record(path.clone())));

    fs::write(&path, b"").expect("empty the record");
    sandbox.join_one().expect("an empty record names no link");
}

#[test]
fn a_record_that_is_no_file_is_not_opened() {
    let sandbox = Sandbox::new();
    let outside = sandbox.file("outside/record", b"");
    let path = sandbox.link("data/game/joined.links", outside);
    let expected = JoinError::Record(path.clone());
    sandbox.refuses(|| sandbox.join_one(), &expected);

    fs::remove_file(&path).expect("remove the link");
    sandbox.dir("data/game/joined.links");
    sandbox.refuses(|| sandbox.join_one(), &expected);

    // Windows makes no named pipe inside a folder.
    #[cfg(unix)]
    {
        fs::remove_dir(&path).expect("remove the folder");
        let made = Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("run mkfifo");
        assert!(made.success(), "mkfifo failed");
        sandbox.refuses(|| sandbox.join_one(), &expected);
    }
}

#[test]
fn a_link_where_the_record_is_written_is_not_followed() {
    let sandbox = Sandbox::new();
    let outside = sandbox.file("outside/file", b"a file");
    let before = snapshot(&sandbox.path("outside"));
    sandbox.link("data/game/joined.links.new", outside);

    sandbox.join_one().expect("a joined folder");
    assert_eq!(snapshot(&sandbox.path("outside")), before);
    assert_eq!(
        entries(&sandbox.path("data/game")),
        [("joined".into(), None), ("joined.links".into(), None)].into()
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the Windows start passes every letter on, and a Windows name cannot hold a double quote or a line break"
)]
fn a_path_larp_cannot_take_is_refused_with_the_character_named() {
    let sandbox = Sandbox::new();
    for (name, exe_name, character) in [
        ("a \"quoted\" one", "game.exe", Character::Quote),
        ("100%", "game.exe", Character::Percent),
        ("a\nb", "game.exe", Character::LineBreak),
        ("a\rb", "game.exe", Character::LineBreak),
        ("shots 12:30", "game.exe", Character::Colon),
        ("plain", "100%.exe", Character::Percent),
    ] {
        let folder = sandbox.path("data").join(name).join("joined");
        sandbox.refuses(
            || {
                join(
                    &Originals {
                        game_folder: &sandbox.path("games/one"),
                        exe: &sandbox.path("downloads/game.exe"),
                        exe_name,
                    },
                    &folder,
                )
            },
            &JoinError::Refused(Refused {
                path: folder.join(exe_name),
                character,
            }),
        );
    }
}

/// One data folder used by both systems keeps one joined folder and one record for each: this
/// system joins into its own and leaves the other system's folder and record untouched.
#[test]
fn each_system_joins_into_its_own_folder_and_record_under_a_shared_data_folder() {
    let sandbox = Sandbox::new();
    let data = sandbox.path("data");
    let ours = joined_folder(&data);
    let (ours_name, theirs_name) = if cfg!(windows) {
        ("joined-windows", "joined")
    } else {
        ("joined", "joined-windows")
    };
    assert_eq!(ours, data.join("game").join(ours_name));
    let theirs = data.join("game").join(theirs_name);
    sandbox.file(format!("data/game/{theirs_name}/save.dat"), b"theirs");
    let their_record = sandbox.file(format!("data/game/{theirs_name}.links"), b"their record");
    let answer = join(
        &Originals {
            game_folder: &sandbox.path("games/one"),
            exe: &sandbox.path("downloads/game.exe"),
            exe_name: "game.exe",
        },
        &ours,
    )
    .expect("a joined folder");
    assert_eq!(answer.folder, ours);
    assert!(
        data.join("game")
            .join(format!("{ours_name}.links"))
            .is_file()
    );
    assert!(ours.join("game.exe").exists());
    assert_eq!(fs::read(theirs.join("save.dat")).unwrap(), b"theirs");
    assert_eq!(fs::read(&their_record).unwrap(), b"their record");
}

#[test]
fn originals_with_those_characters_work() {
    // A Windows name cannot hold a double quote or a line break, and its start
    // passes on what `cmd` would read.
    #[cfg(unix)]
    let (folder, file) = ("100%/a \"quoted\"\none", "100%/exe\r/game.exe");
    #[cfg(windows)]
    let (folder, file) = ("100%/a & ^(b)! one", "100%/%PATH% exe/game.exe");
    let sandbox = Sandbox::new();
    let config = sandbox.file(Path::new(folder).join(CONFIG), b"<Game/>");
    let exe = sandbox.file(file, EXE);

    let answer = sandbox.join(folder, file).expect("a joined folder");
    assert_eq!(
        entries(&answer.folder),
        links([(CONFIG, &config), ("game.exe", &exe)])
    );
    assert_eq!(fs::read(answer.exe).expect("read the exe"), EXE);
}

#[test]
fn the_answer_gives_the_joined_folders_path_without_links() {
    let sandbox = Sandbox::new();
    sandbox.link("100%", sandbox.path("data"));

    let answer = join(
        &Originals {
            game_folder: &sandbox.path("games/one"),
            exe: &sandbox.path("downloads/game.exe"),
            exe_name: "game.exe",
        },
        &sandbox.path("100%/new/deeper/joined"),
    )
    .expect("a joined folder");
    assert_eq!(answer.folder, sandbox.path("data/new/deeper/joined"));
    assert_eq!(fs::read(answer.exe).expect("read the exe"), EXE);
}

#[test]
#[cfg_attr(
    windows,
    ignore = "NTFS takes the room of a file grown with set_len, which a 64 GB file does not find on a runner"
)]
fn five_thousand_entries_are_joined_within_a_second_and_nothing_is_copied() {
    let sandbox = Sandbox::new();
    for index in 0..4_998 {
        sandbox.file(format!("games/one/entry-{index:04}"), b"");
    }
    let large = sandbox.file("games/one/large.bin", b"");
    File::create(&large)
        .and_then(|file| file.set_len(1 << 36))
        .expect("make a file of 64 GB that takes no room");

    // The fastest of several: a busy machine slows single ones down.
    let fastest = (0..5)
        .map(|index| {
            let folder = sandbox.path(format!("data/game/joined-{index}"));
            let start = Instant::now();
            let answer = join(
                &Originals {
                    game_folder: &sandbox.path("games/one"),
                    exe: &sandbox.path("downloads/game.exe"),
                    exe_name: "game.exe",
                },
                &folder,
            )
            .expect("a joined folder");
            let took = start.elapsed();
            let entries = entries(&answer.folder);
            assert_eq!(entries.len(), 5_001);
            assert_eq!(
                entries.values().filter(|target| target.is_none()).count(),
                0
            );
            took
        })
        .min()
        .expect("five calls");
    assert!(fastest < Duration::from_secs(1), "took {fastest:?}");
}

/// The drive a path lies on.
#[cfg(unix)]
fn drive(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().map(|metadata| metadata.dev())
}

#[cfg(windows)]
fn drive(path: &Path) -> Option<u64> {
    let handle = winapi_util::Handle::from_path_any(path).ok()?;
    winapi_util::file::information(&handle)
        .ok()
        .map(|file| file.volume_serial_number())
}

/// Folders a test may write in, on another drive than the temporary folder on
/// a Linux or Windows runner.
#[cfg(unix)]
const OTHER_DRIVES: [&str; 3] = ["/dev/shm", "/var/tmp", "/tmp"];

#[cfg(windows)]
const OTHER_DRIVES: [&str; 1] = [env!("CARGO_TARGET_TMPDIR")];

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "a macOS runner has its temporary folders on one drive"
)]
fn originals_on_another_drive_work() {
    let sandbox = Sandbox::new();
    let here = drive(&sandbox.top).expect("this drive");
    let Some(other) = OTHER_DRIVES
        .map(Path::new)
        .into_iter()
        .find(|folder| drive(folder).is_some_and(|found| found != here))
    else {
        eprintln!("skipped: no folder on another drive");
        return;
    };
    let drive = Sandbox::in_folder(other);

    let answer = join(
        &Originals {
            game_folder: &drive.path("games/one"),
            exe: &drive.path("downloads/game.exe"),
            exe_name: "game.exe",
        },
        &sandbox.joined(),
    )
    .expect("a joined folder");
    assert_eq!(fs::read(answer.exe).expect("read the exe"), EXE);
    assert_eq!(
        fs::read(answer.folder.join(CONFIG)).expect("read the config"),
        b"<Game/>"
    );
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "only Windows needs a privilege for a symbolic link to a file on another drive"
)]
fn a_file_on_another_drive_without_the_symlink_right_is_its_own_problem() {
    #[cfg(windows)]
    {
        let sandbox = Sandbox::new();
        let here = drive(&sandbox.top).expect("this drive");
        let Some(other) = OTHER_DRIVES
            .map(Path::new)
            .into_iter()
            .find(|folder| drive(folder).is_some_and(|found| found != here))
        else {
            eprintln!("skipped: no folder on another drive");
            return;
        };
        let drive = Sandbox::in_folder(other);
        let before = snapshot(&drive.top);
        let answer = join(
            &Originals {
                game_folder: &drive.path("games/one"),
                exe: &drive.path("downloads/game.exe"),
                exe_name: "game.exe",
            },
            &sandbox.joined(),
        );

        match answer {
            Ok(joined) => {
                // This process holds the right: an administrator or Developer Mode.
                assert_eq!(fs::read(joined.exe).expect("read the exe"), EXE);
                assert_eq!(
                    fs::read(joined.folder.join(CONFIG)).expect("read the config"),
                    b"<Game/>"
                );
                assert_eq!(
                    entries(&joined.folder),
                    links([
                        (CONFIG, &drive.path("games/one").join(CONFIG)),
                        ("game.exe", &drive.path("downloads/game.exe")),
                    ])
                );
            }
            Err(error) => {
                // Without it the join names its own problem and copies nothing.
                assert!(
                    matches!(error, JoinError::CrossDrive { .. }),
                    "expected the cross-drive problem, got {error:?}"
                );
                assert_eq!(entries(&sandbox.joined()), BTreeMap::new());
            }
        }
        assert_eq!(snapshot(&drive.top), before, "an original changed");
    }
}

/// The same folder reached through this computer's own share of its drive, as a network share is
/// reached; `None` where the drive is not shared.
#[cfg(windows)]
fn through_a_share(folder: &Path) -> Option<PathBuf> {
    let (drive, rest) = folder.to_str()?.split_once(':')?;
    let shared = PathBuf::from(format!(r"\\localhost\{drive}${rest}"));
    shared.is_dir().then_some(shared)
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "only Windows reaches a network share under a path of its own"
)]
fn originals_on_a_network_share_work() {
    #[cfg(windows)]
    {
        let sandbox = Sandbox::new();
        sandbox.file("games/one/data/inner", b"inner");
        let Some(shared) = through_a_share(&sandbox.top) else {
            eprintln!("skipped: this computer does not share its drive");
            return;
        };
        let answer = join(
            &Originals {
                game_folder: &shared.join("games").join("one"),
                exe: &shared.join("downloads").join("game.exe"),
                exe_name: "game.exe",
            },
            &sandbox.joined(),
        );

        match answer {
            Ok(joined) => {
                // This process holds the right: an administrator or Developer Mode.
                assert_eq!(fs::read(joined.exe).expect("read the exe"), EXE);
                assert_eq!(
                    fs::read(joined.folder.join(CONFIG)).expect("read the config"),
                    b"<Game/>"
                );
                assert_eq!(
                    fs::read(joined.folder.join("data").join("inner")).expect("read the folder"),
                    b"inner"
                );
            }
            Err(error) => assert!(
                matches!(error, JoinError::CrossDrive { .. }),
                "expected the cross-drive problem, got {error:?}"
            ),
        }
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "only Windows marks a file offline")]
fn an_exe_a_cloud_drive_keeps_offline_is_joined() {
    let sandbox = Sandbox::new();
    let marked = Command::new("attrib")
        .arg("+O")
        .arg(sandbox.path("downloads/game.exe"))
        .status()
        .expect("run attrib");
    assert!(marked.success(), "attrib failed");

    let answer = sandbox.join_one().expect("a joined folder");
    assert_eq!(fs::read(answer.exe).expect("read the exe"), EXE);
}

#[test]
fn links_in_the_game_folder_name_nothing_outside_it() {
    let sandbox = Sandbox::new();
    let game = sandbox.path("games/one");
    sandbox.dir("drive/video");
    sandbox.file("drive/video/intro", b"intro");
    sandbox.file("drive/sound.bin", b"sound");
    sandbox.file("home/.ssh/key", b"key");
    sandbox.link("way", sandbox.path("drive"));
    sandbox.link("games/one/video", sandbox.path("way/video"));
    sandbox.link("games/one/sound.bin", "../../drive/sound.bin");
    sandbox.link("games/one/keys", "../../home/.ssh");
    sandbox.link("games/one/key", "../../home/.ssh/key");
    sandbox.link("games/one/up", "..");
    let inner = sandbox.file("games/one/data/inner", b"inner");
    sandbox.link("games/one/shortcut", "data/inner");
    let exe = sandbox.path("downloads/game.exe");

    let answer = sandbox.join_one().expect("a joined folder");
    assert_eq!(answer.read_only, vec![exe.clone(), game.clone()]);
    assert_eq!(
        entries(&answer.folder),
        links([
            (CONFIG, &game.join(CONFIG)),
            ("video", &game.join("video")),
            ("sound.bin", &game.join("sound.bin")),
            ("keys", &game.join("keys")),
            ("key", &game.join("key")),
            ("up", &game.join("up")),
            ("data", &game.join("data")),
            ("shortcut", &inner),
            ("game.exe", &exe),
        ])
    );
}

#[test]
fn a_joined_folder_that_meets_an_original_is_refused() {
    let sandbox = Sandbox::new();
    let game = sandbox.path("games/one");
    let exe = sandbox.path("downloads/game.exe");
    sandbox.file(Path::new("data/game/joined/in").join(CONFIG), b"<Game/>");
    sandbox.file("data/game/joined/in/game.exe", EXE);
    let inner = sandbox.path("data/game/joined/in");
    sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");
    sandbox.link("games/two/loop", &inner);
    let two = sandbox.path("games/two");

    for (game_folder, exe, folder, original) in [
        (&game, &exe, game.clone(), &game),
        (&game, &exe, game.join("joined"), &game),
        (&inner, &exe, sandbox.joined(), &inner),
        (
            &game,
            &inner.join("game.exe"),
            sandbox.joined(),
            &inner.join("game.exe"),
        ),
        (&game, &exe, sandbox.path("downloads/joined"), &exe),
        (&two, &exe, sandbox.joined(), &inner),
    ] {
        sandbox.refuses(
            || {
                join(
                    &Originals {
                        game_folder,
                        exe,
                        exe_name: "game.exe",
                    },
                    &folder,
                )
            },
            &JoinError::Overlap {
                folder: folder.clone(),
                original: original.clone(),
            },
        );
    }
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows keeps no mode that refuses writing into a folder"
)]
fn a_joined_folder_that_cannot_be_written_is_named_and_filled_later() {
    let sandbox = Sandbox::new();
    let joined = sandbox.dir("data/game/joined");
    set_mode(&joined, 0o555);
    let answer = sandbox.join_one();
    set_mode(&joined, 0o755);
    assert_eq!(
        answer,
        Err(JoinError::Unusable {
            path: joined.join(CONFIG),
            kind: io::ErrorKind::PermissionDenied,
        })
    );
    assert_eq!(entries(&joined), BTreeMap::new());

    sandbox.join_one().expect("a joined folder");
    assert_eq!(
        entries(&joined),
        links([
            (CONFIG, &sandbox.path("games/one").join(CONFIG)),
            ("game.exe", &sandbox.path("downloads/game.exe")),
        ])
    );
}

#[test]
fn an_empty_folder_where_a_folders_link_was_is_a_cut_short_junction_on_windows_alone() {
    let sandbox = Sandbox::new();
    let data = sandbox.dir("games/one/data");
    let joined = sandbox.join_one().expect("a joined folder").folder;
    let place = joined.join("data");
    // What a junction cut short between making its folder and pointing it
    // leaves behind.
    #[cfg(unix)]
    fs::remove_file(&place).expect("remove the link");
    #[cfg(windows)]
    fs::remove_dir(&place).expect("remove the junction");
    sandbox.dir("data/game/joined/data");

    let answer = sandbox.join_one().expect("a joined folder");
    let mut expected = links([
        (CONFIG, &sandbox.path("games/one").join(CONFIG)),
        ("game.exe", &sandbox.path("downloads/game.exe")),
    ]);
    if cfg!(windows) {
        assert_eq!(answer.kept, Vec::<PathBuf>::new());
        expected.extend(links([("data", &data)]));
    } else {
        // A symlink is made in one step, so the folder is the game's own.
        assert_eq!(answer.kept, vec![place]);
        expected.insert("data".into(), None);
    }
    assert_eq!(entries(&joined), expected);
}

#[test]
fn an_empty_folder_the_game_made_where_a_file_link_was_stays() {
    let sandbox = Sandbox::new();
    sandbox.file("games/one/pack.bin", b"a pack");
    let joined = sandbox.join_one().expect("a joined folder").folder;
    let place = joined.join("pack.bin");
    fs::remove_file(&place).expect("remove the link");
    sandbox.dir("data/game/joined/pack.bin");

    let answer = sandbox.join_one().expect("a joined folder");
    assert_eq!(answer.kept, vec![place.clone()]);
    assert!(place.is_dir(), "the empty folder stays");
}

#[test]
#[cfg_attr(
    not(any(windows, target_os = "macos")),
    ignore = "only a case-insensitive drive lets another letter case name the same folder"
)]
fn a_joined_folder_spelled_in_another_letter_case_meets_an_original() {
    let sandbox = Sandbox::new();
    let game = sandbox.path("games/one");
    let exe = sandbox.path("downloads/game.exe");
    let other = game.parent().expect("a parent").join(
        game.file_name()
            .expect("a name")
            .to_str()
            .expect("text")
            .to_uppercase(),
    );
    let before = snapshot(&sandbox.top);
    let answer = join(
        &Originals {
            game_folder: &game,
            exe: &exe,
            exe_name: "game.exe",
        },
        &other.join("joined"),
    );
    match answer {
        Err(JoinError::Overlap { folder, original }) => {
            assert_eq!(original, game);
            assert!(folder.ends_with("joined"), "{}", folder.display());
        }
        other => panic!("expected an overlap, got {other:?}"),
    }
    assert_eq!(snapshot(&sandbox.top), before);
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "only Windows links a file under a second name the record knows by identity"
)]
fn a_record_cannot_make_a_name_go_through_a_folder_spelled_in_another_case() {
    let sandbox = Sandbox::new();
    let save = sandbox.file("data/game/joined/save", b"a save");
    let copy = sandbox.path("data/game/joined/copy");
    fs::hard_link(&save, &copy).expect("make a second name");
    sandbox.join_one().expect("a joined folder");
    sandbox.file(
        "data/game/joined.links",
        &record(&[(OsStr::new("save"), &copy)]),
    );
    let joined = sandbox.joined();
    let other = joined.parent().expect("a parent").join(
        joined
            .file_name()
            .expect("a name")
            .to_str()
            .expect("text")
            .to_uppercase(),
    );

    let answer = join(
        &Originals {
            game_folder: &sandbox.path("games/one"),
            exe: &sandbox.path("downloads/game.exe"),
            exe_name: "game.exe",
        },
        &other,
    )
    .expect("a joined folder");
    assert_eq!(answer.kept, Vec::<PathBuf>::new());
    assert_eq!(fs::read(&save).expect("read the save"), b"a save");
    assert_eq!(fs::read(&copy).expect("read the second name"), b"a save");
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "the on-disk spelling of an existing folder comes back from Windows' canonicalize"
)]
fn a_second_call_spelled_in_another_letter_case_answers_the_folders_own() {
    let sandbox = Sandbox::new();
    let first = sandbox.join_one().expect("a joined folder");
    let joined = first.folder.clone();
    let spelled = joined.parent().expect("a parent").join(
        joined
            .file_name()
            .expect("a name")
            .to_str()
            .expect("text")
            .to_uppercase(),
    );
    let before = snapshot(&sandbox.top);
    let answer = join(
        &Originals {
            game_folder: &sandbox.path("games/one"),
            exe: &sandbox.path("downloads/game.exe"),
            exe_name: "game.exe",
        },
        &spelled,
    )
    .expect("a joined folder");
    assert_eq!(answer, first);
    assert_eq!(snapshot(&sandbox.top), before);
}

#[test]
#[cfg_attr(
    not(any(windows, target_os = "macos")),
    ignore = "only a case-insensitive drive lets another letter case name the same folder"
)]
fn a_joined_folder_beside_the_exe_in_another_letter_case_meets_the_exe() {
    let sandbox = Sandbox::new();
    let exe = sandbox.path("downloads/game.exe");
    let downloads = exe.parent().expect("a parent");
    let spelled = downloads.parent().expect("a parent").join(
        downloads
            .file_name()
            .expect("a name")
            .to_str()
            .expect("text")
            .to_uppercase(),
    );
    let before = snapshot(&sandbox.top);
    let answer = join(
        &Originals {
            game_folder: &sandbox.path("games/one"),
            exe: &exe,
            exe_name: "game.exe",
        },
        &spelled.join("joined"),
    );
    match answer {
        Err(JoinError::Overlap { original, .. }) => assert_eq!(original, exe),
        other => panic!("expected an overlap, got {other:?}"),
    }
    assert_eq!(snapshot(&sandbox.top), before);
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "only Windows makes a folder's link in two steps, leaving the empty folder behind"
)]
fn an_empty_folder_at_a_dropped_folders_link_is_removed_on_the_next_call() {
    let sandbox = Sandbox::new();
    sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");
    sandbox.dir("games/one/data");
    sandbox.join_one().expect("a joined folder");
    let place = sandbox.joined().join("data");
    fs::remove_dir(&place).expect("remove the junction");
    sandbox.dir("data/game/joined/data");

    let answer = sandbox
        .join("games/two", "downloads/game.exe")
        .expect("a joined folder");
    assert_eq!(answer.kept, Vec::<PathBuf>::new());
    assert!(!place.exists(), "the empty folder is gone");
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "only Windows makes a folder's link in two steps, leaving the empty folder behind"
)]
fn a_non_empty_folder_the_game_made_at_a_dropped_folders_link_stays() {
    let sandbox = Sandbox::new();
    sandbox.file(Path::new("games/two").join(CONFIG), b"<Game/>");
    sandbox.dir("games/one/data");
    sandbox.join_one().expect("a joined folder");
    let place = sandbox.joined().join("data");
    fs::remove_dir(&place).expect("remove the junction");
    sandbox.dir("data/game/joined/data");
    sandbox.file("data/game/joined/data/save", b"a save");

    let answer = sandbox
        .join("games/two", "downloads/game.exe")
        .expect("a joined folder");
    assert_eq!(answer.kept, Vec::<PathBuf>::new());
    assert_eq!(
        fs::read(place.join("save")).expect("read the save"),
        b"a save"
    );
}
