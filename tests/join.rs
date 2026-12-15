//! The joined folder's tests build their own small folders: no real game's files
//! are touched, and every game's exe here is `game.exe`.
//!
//! The suite's helpers lean on Unix links, modes and names; its porting to Windows and macOS is
//! row P2's (P2-h), where each case an OS cannot represent gains its own form.

#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use sixstar::engine::find::join::{JoinError, Joined, Originals, join};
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
        let top = fs::canonicalize(top).expect("resolve the sandbox folder");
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

    fn link(&self, path: impl AsRef<Path>, target: impl AsRef<Path>) -> PathBuf {
        let path = self.path(path);
        symlink(target, &path).expect("make a link");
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

/// Everything in a folder and the folder itself: mode, both change times and
/// content. The second time moves with every change, a mode set back included.
type Snapshot = BTreeMap<PathBuf, (u32, (i64, i64), (i64, i64), Content)>;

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
        let modified = (metadata.mtime(), metadata.mtime_nsec());
        let changed = (metadata.ctime(), metadata.ctime_nsec());
        seen.insert(path, (metadata.mode(), modified, changed, content));
    }
    seen
}

/// Each name right in a folder, with its target when it is a link.
fn entries(folder: &Path) -> BTreeMap<OsString, Option<PathBuf>> {
    fs::read_dir(folder)
        .expect("read a folder")
        .map(|entry| {
            let entry = entry.expect("read an entry");
            (entry.file_name(), fs::read_link(entry.path()).ok())
        })
        .collect()
}

/// What [`entries`] gives for links to these targets.
fn links<const N: usize>(expected: [(&str, &Path); N]) -> BTreeMap<OsString, Option<PathBuf>> {
    expected
        .map(|(name, target)| (name.into(), Some(target.to_path_buf())))
        .into()
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set a mode");
}

#[test]
fn every_entry_and_the_exe_are_joined_under_their_names() {
    let sandbox = Sandbox::new();
    let game = sandbox.path("games/one");
    sandbox.file("games/one/data/level.bin", b"a level");
    sandbox.file("games/one/pack.bin", b"a pack");
    sandbox.file("games/one/.hidden", b"hidden");
    sandbox.file("games/one/empty", b"");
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
    let names = [
        b"line\nbreak".as_slice(),
        b"not utf-8 \xFF\xFE",
        "zażółć \"100%\"".as_bytes(),
        b" ",
    ];
    for name in names {
        fs::write(one.join(OsStr::from_bytes(name)), b"").expect("write a file");
    }
    let exe = sandbox.path("downloads/game.exe");

    let joined = sandbox.join_one().expect("a joined folder").folder;
    let mut expected = links([(CONFIG, &one.join(CONFIG)), ("game.exe", &exe)]);
    expected.extend(names.map(|name| {
        let name = OsString::from_vec(name.to_vec());
        let target = one.join(&name);
        (name, Some(target))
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
        expected.insert(name.clone().into(), Some(two.join(name)));
    }
    let first = two.join("both-0000");
    for (joined_before, reached) in [(false, Some(&first)), (true, None), (true, Some(&first))] {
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
            while fs::read_link(&place).ok().as_ref() != reached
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

/// The record's bytes for these names and targets.
fn record(links: &[(&[u8], &Path)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (name, target) in links {
        bytes.extend_from_slice(name);
        bytes.push(0);
        bytes.extend_from_slice(target.as_os_str().as_bytes());
        bytes.push(0);
    }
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
        b"../../../outside/link".as_slice(),
        link.as_os_str().as_bytes(),
        b"..",
        b".",
        b"",
        b"link/",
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
        (b"save.dat".as_slice(), outside.as_path()),
        (b"saves", &outside),
        (b"other", &sandbox.top),
        (b"same", &outside),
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
fn a_damaged_record_is_named() {
    let sandbox = Sandbox::new();
    let path = sandbox.path("data/game/joined.links");
    for bytes in [b"text".as_slice(), b"name\0", b"name\0/a\0name\0", b"\0"] {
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

    fs::remove_dir(&path).expect("remove the folder");
    let made = Command::new("mkfifo")
        .arg(&path)
        .status()
        .expect("run mkfifo");
    assert!(made.success(), "mkfifo failed");
    sandbox.refuses(|| sandbox.join_one(), &expected);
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
fn a_path_larp_cannot_take_is_refused_with_the_character_named() {
    let sandbox = Sandbox::new();
    for (name, exe_name, character) in [
        ("a \"quoted\" one", "game.exe", Character::Quote),
        ("100%", "game.exe", Character::Percent),
        ("a\nb", "game.exe", Character::LineBreak),
        ("a\rb", "game.exe", Character::LineBreak),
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

#[test]
fn originals_with_those_characters_work() {
    let sandbox = Sandbox::new();
    let config = sandbox.file(Path::new("100%/a \"quoted\"\none").join(CONFIG), b"<Game/>");
    let exe = sandbox.file("100%/exe\r/game.exe", EXE);

    let answer = sandbox
        .join("100%/a \"quoted\"\none", "100%/exe\r/game.exe")
        .expect("a joined folder");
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

#[test]
fn originals_on_another_drive_work() {
    let sandbox = Sandbox::new();
    let here = fs::metadata(&sandbox.top).expect("this drive").dev();
    let other = ["/dev/shm", "/var/tmp", "/tmp"]
        .map(Path::new)
        .into_iter()
        .find(|folder| fs::metadata(folder).is_ok_and(|found| found.dev() != here))
        .expect("a folder on another drive");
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
