//! The search's tests build their own small folders: no real game's files are
//! touched, and every game's exe here is `game.exe`.
//!
//! A case a system cannot hold, such as a name only Unix allows, is skipped on
//! that system by its test, with the reason.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use sixstar::engine::find::{
    Cancel, Character, ConfigProblem, ExeLook, ExePlace, FolderAnswer, FolderOutcome, FolderPlace,
    FoundExe, FoundFolder, GameFolderHow, Problem, ProblemKind, Refused, Stop, StoppedEarly,
    exe_from_folder, folder_from_exe,
};

const EXE: &[u8] = b"MZ this is no real program";
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Writes a config of the measured shape, with its byte order mark.
fn config_bytes(entries: &[(&str, bool)]) -> Vec<u8> {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Game configVersion=\"1\">\n  <TitleId>00000000</TitleId>\n  <ExecutableList>\n",
    );
    for (name, development) in entries {
        xml.push_str("    <Executable Name=\"");
        xml.push_str(name);
        xml.push_str("\" Id=\"Game\" TargetDeviceFamily=\"Scarlett\" OverrideDisplayName=\"My Game\" IsDevOnly=\"");
        xml.push_str(if *development { "true" } else { "false" });
        xml.push_str("\" />\n");
    }
    xml.push_str("  </ExecutableList>\n</Game>\n");
    let mut bytes = BOM.to_vec();
    bytes.extend_from_slice(xml.as_bytes());
    bytes
}

/// A folder of the test's own, removed when the test ends.
///
/// A search looks at the folders around the picked one, so the root lies two
/// levels down in folders no other test writes into. It holds a file, so that
/// a game folder right in it was not unpacked into a folder of its own.
struct Sandbox {
    top: PathBuf,
    root: PathBuf,
}

static NEXT: AtomicU32 = AtomicU32::new(0);

impl Sandbox {
    #[expect(
        clippy::create_dir,
        reason = "a fresh folder of its own: an existing name must be an error"
    )]
    fn new() -> Self {
        let top = std::env::temp_dir().join(format!(
            "sixstar-find-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&top).expect("create the sandbox folder");
        let top = plain(fs::canonicalize(top).expect("resolve the sandbox folder"));
        let root = native(&top.join("around/root"));
        fs::create_dir_all(&root).expect("create the root folder");
        fs::write(root.join("readme.txt"), b"text").expect("write the root's file");
        Self { top, root }
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn dir(&self, path: impl AsRef<Path>) -> PathBuf {
        let path = native(&self.root.join(path));
        fs::create_dir_all(&path).expect("create a folder");
        path
    }

    fn file(&self, path: impl AsRef<Path>, contents: &[u8]) -> PathBuf {
        let path = native(&self.root.join(path));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create the parent folder");
        }
        fs::write(&path, contents).expect("write a file");
        path
    }

    /// Writes a game config of the measured shape, with its byte order mark.
    fn config(&self, folder: impl AsRef<Path>, entries: &[(&str, bool)]) -> PathBuf {
        self.file(
            folder.as_ref().join("MicrosoftGame.Config"),
            &config_bytes(entries),
        )
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.top));
    }
}

/// A full path as the search gives it back: on Windows without the `\\?\` that
/// `canonicalize` puts in front, under which `/` would part no names.
fn plain(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(rest) = path.to_str().and_then(|text| text.strip_prefix(r"\\?\"))
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(rest);
    }
    path
}

/// A path spelled with this system's own separators, as `canonicalize` and
/// `read_dir` spell the paths the search gives back.
fn native(path: &Path) -> PathBuf {
    path.components().collect()
}

/// Makes a link to a file or folder. Windows links a folder, or a target not
/// there, with a junction, which needs no privilege; a file's symlink needs one.
fn make_link(target: impl AsRef<Path>, link: impl AsRef<Path>) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("make a link");
    #[cfg(windows)]
    {
        // A target is written in Windows' own separators.
        let target = target.as_ref();
        let target = target.to_str().map_or_else(
            || target.to_path_buf(),
            |text| PathBuf::from(text.replace('/', "\\")),
        );
        if target.is_file() {
            std::os::windows::fs::symlink_file(target, link).expect("make a link");
        } else {
            junction::create(target, link).expect("make a junction");
        }
    }
}

/// A name that is no Unicode text: Unix bytes that are not UTF-8, or Windows
/// UTF-16 with a lone surrogate.
fn not_unicode(unix: &[u8], windows: &[u16]) -> OsString {
    #[cfg(unix)]
    {
        let _ = windows;
        OsString::from_vec(unix.to_vec())
    }
    #[cfg(windows)]
    {
        let _ = unix;
        OsString::from_wide(windows)
    }
}

/// A folder mode `000`, restored when the test ends.
struct Locked {
    path: PathBuf,
}

impl Locked {
    #[cfg(unix)]
    fn new(path: PathBuf) -> Self {
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).expect("lock a folder");
        Self { path }
    }

    /// The tests that lock are skipped on Windows, which takes a read right away
    /// only through an access list that std cannot set.
    #[cfg(windows)]
    fn new(path: PathBuf) -> Self {
        let locked = Self { path };
        panic!("{} cannot be locked on Windows", locked.path.display())
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        #[cfg(unix)]
        fs::set_permissions(&self.path, fs::Permissions::from_mode(0o700))
            .expect("unlock a folder");
    }
}

/// The settled game folder, the exe search, and the problems beside it.
fn settled(answer: FolderAnswer) -> (PathBuf, GameFolderHow, ExeLook, Vec<Problem>) {
    match answer.outcome {
        FolderOutcome::Game {
            folder,
            how,
            exe: look,
        } => (folder, how, look, answer.problems),
        other => panic!("expected a game folder, got {other:?}"),
    }
}

/// The several game folders below the pick, and the problems beside them.
fn several_folders(answer: FolderAnswer) -> (Vec<PathBuf>, Vec<Problem>) {
    match answer.outcome {
        FolderOutcome::Several(folders) => (folders, answer.problems),
        other => panic!("expected several game folders, got {other:?}"),
    }
}

/// The problems beside a pick that found no game folder.
fn no_game_folder(answer: FolderAnswer) -> Vec<Problem> {
    match answer.outcome {
        FolderOutcome::NotAGameFolder => answer.problems,
        other => panic!("expected no game folder, got {other:?}"),
    }
}

/// The picked folder's config problem, and the problems beside it.
fn config_problem(answer: FolderAnswer) -> (ConfigProblem, Vec<Problem>) {
    match answer.outcome {
        FolderOutcome::Config(problem) => (problem, answer.problems),
        other => panic!("expected a config problem, got {other:?}"),
    }
}

/// Runs a search on its own thread and panics when it takes too long, as one
/// that opened a named pipe would.
fn within<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let answer = work();
        if let Err(error) = sender.send(answer) {
            eprintln!("the test's receiver is gone: {error}");
        }
    });
    receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("the search finished without opening a named pipe")
}

fn named_pipe(path: &Path) {
    let status = Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed");
}

/// Fills a folder with empty files.
fn crowd(folder: &Path, count: u32) {
    for index in 0..count {
        fs::write(folder.join(format!("filler-{index:05}")), b"").expect("write a filler");
    }
}

fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .is_some_and(|uid| uid.trim() == "0")
}

#[test]
fn an_exe_in_the_game_folder_is_found() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (folder, how, look, problems) = settled(answer);
    assert_eq!(folder, game);
    assert_eq!(how, GameFolderHow::Picked);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
    assert_eq!(look.wanted, vec!["game.exe".to_owned()]);
    assert_eq!(problems, Vec::new());
    assert_eq!(look.problems, Vec::new());
}

#[test]
fn an_exe_in_a_subfolder_is_found() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("bin/game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InSubfolder
        }]
    );
}

#[test]
fn an_exe_two_subfolder_levels_down_is_found() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("one/two/game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InSubfolderTwoLevels
        }]
    );
}

#[test]
fn an_exe_in_a_folder_beside_the_game_folder_is_found() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file("picked/side/game.exe", EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::BesideFolder
        }]
    );
}

#[test]
fn an_exe_loose_beside_the_game_folder_is_found() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file("picked/game.exe", EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::LooseBesideFolder
        }]
    );
}

#[test]
fn matches_come_back_nearest_first() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let in_folder = sandbox.file(game.join("game.exe"), EXE);
    let one_level = sandbox.file(game.join("one/game.exe"), EXE);
    let two_levels = sandbox.file(game.join("one/two/game.exe"), EXE);
    let beside = sandbox.file("picked/side/game.exe", EXE);
    let loose = sandbox.file("picked/game.exe", EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![
            FoundExe {
                path: in_folder,
                place: ExePlace::InFolder
            },
            FoundExe {
                path: one_level,
                place: ExePlace::InSubfolder
            },
            FoundExe {
                path: two_levels,
                place: ExePlace::InSubfolderTwoLevels
            },
            FoundExe {
                path: beside,
                place: ExePlace::BesideFolder
            },
            FoundExe {
                path: loose,
                place: ExePlace::LooseBesideFolder
            },
        ]
    );
}

#[test]
fn an_exes_name_matches_ignoring_case() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("GAME.EXE"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
fn a_non_ascii_name_matches_ignoring_case() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("GÄME.EXE", false)]);
    let exe = sandbox.file(game.join("gäme.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
fn a_final_sigma_matches_its_middle_form() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("Game\u{3a3}.exe", false)]);
    let exe = sandbox.file(game.join("game\u{3c3}.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe.clone(),
            place: ExePlace::InFolder
        }]
    );
    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: game,
            place: FolderPlace::ExeFolder
        }]
    );
}

#[test]
fn a_final_sigma_matches_its_final_form() {
    for config in ["Game\u{3a3}.exe", "game\u{3c3}.exe"] {
        let sandbox = Sandbox::new();
        let game = sandbox.dir("game");
        sandbox.config(&game, &[(config, false)]);
        let exe = sandbox.file(game.join("game\u{3c2}.exe"), EXE);

        let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
        let (_, _, look, _) = settled(answer);
        assert_eq!(
            look.found,
            vec![FoundExe {
                path: exe.clone(),
                place: ExePlace::InFolder
            }],
            "{config}"
        );
        let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
        assert_eq!(
            answer.found,
            vec![FoundFolder {
                path: game,
                place: FolderPlace::ExeFolder
            }],
            "{config}"
        );
    }
}

#[test]
fn a_dotted_capital_i_matches_on_macos_and_linux_alone() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("\u{130}.exe", false)]);
    let exe = sandbox.file(game.join("i\u{307}.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    if cfg!(windows) {
        assert_eq!(look.found, Vec::new());
        assert_eq!(answer.found, Vec::new());
    } else {
        assert_eq!(
            look.found,
            vec![FoundExe {
                path: exe,
                place: ExePlace::InFolder
            }]
        );
        assert_eq!(
            answer.found,
            vec![FoundFolder {
                path: game,
                place: FolderPlace::ExeFolder
            }]
        );
    }
}

// Windows compares names by single-letter upper case, which leaves the small sharp s apart
// from the capital.
#[cfg(not(windows))]
#[test]
fn a_capital_sharp_s_matches_its_lowercase_name() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("\u{1e9e}.exe", false)]);
    let exe = sandbox.file(game.join("\u{df}.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: game,
            place: FolderPlace::ExeFolder
        }]
    );
}

#[test]
fn a_non_mz_file_a_folder_and_an_empty_file_are_no_exes() {
    let sandbox = Sandbox::new();
    let text = sandbox.dir("text");
    sandbox.config(&text, &[("game.exe", false)]);
    sandbox.file(text.join("GAME.EXE"), b"XY no executable");
    let lower = sandbox.dir("lower");
    sandbox.config(&lower, &[("game.exe", false)]);
    sandbox.file(lower.join("game.exe"), b"mz lower case is no match");
    let empty = sandbox.dir("empty");
    sandbox.config(&empty, &[("game.exe", false)]);
    sandbox.file(empty.join("Game.Exe"), b"");
    let folder = sandbox.dir("folder");
    sandbox.config(&folder, &[("game.exe", false)]);
    sandbox.dir(folder.join("gAmE.ExE"));

    for game in [text, lower, empty, folder] {
        let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
        let (_, _, look, _) = settled(answer);
        assert_eq!(look.found, Vec::new(), "{}", game.display());
    }
}

#[test]
fn two_names_for_one_file_count_once() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(
        &game,
        &[
            ("game.exe", false),
            ("GAME.EXE", false),
            ("bin\\game.exe", false),
        ],
    );
    let exe = sandbox.file(game.join("game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
#[cfg_attr(
    any(windows, target_os = "macos"),
    ignore = "names that differ only in case are one name on this system's drive"
)]
fn two_directory_names_for_one_file_count_once() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("game.exe"), EXE);
    let other_name = game.join("GAME.EXE");
    fs::hard_link(&exe, &other_name).expect("make a hard link");

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: other_name,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
fn a_second_name_of_the_exe_in_another_folder_counts_once() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("game.exe"), EXE);
    let second = sandbox.dir("picked/side").join("game.exe");
    fs::hard_link(&exe, &second).expect("make a hard link");

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
fn nothing_found_names_the_exe_and_the_folders() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let zulu = sandbox.dir(game.join("zulu"));
    let alpha = sandbox.dir(game.join("alpha"));
    let picked = sandbox.dir("picked");
    let side = sandbox.dir("picked/side");

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(look.found, Vec::new());
    assert_eq!(look.wanted, vec!["game.exe".to_owned()]);
    assert_eq!(look.looked_in, vec![game, alpha, zulu, picked, side]);
    assert_eq!(look.problems, Vec::new());
}

#[test]
fn a_picked_folder_below_holds_the_one_game_folder() {
    let sandbox = Sandbox::new();
    let outer = sandbox.dir("outer");
    let sub = sandbox.dir("outer/sub");
    sandbox.config(&sub, &[("game.exe", false)]);
    let exe = sandbox.file(sub.join("game.exe"), EXE);

    let answer = exe_from_folder(&outer, &Cancel::new()).expect("a folder search");
    let (folder, how, look, problems) = settled(answer);
    assert_eq!(folder, sub);
    assert_eq!(how, GameFolderHow::Below);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
    assert_eq!(problems, Vec::new());
}

#[test]
fn an_exe_pick_that_finds_nothing_names_every_folder_searched() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("picked/bin/game.exe", EXE);
    let sub = sandbox.dir("picked/bin/sub");
    let picked = sandbox.dir("picked");
    let side = sandbox.dir("picked/side");

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.found, Vec::new());
    assert_eq!(
        answer.looked_in,
        vec![
            sandbox.root().join("picked/bin"),
            sub,
            picked,
            side,
            sandbox.root().to_path_buf()
        ]
    );
}

#[test]
fn several_game_folders_below_come_back_in_order() {
    let sandbox = Sandbox::new();
    let outer = sandbox.dir("outer");
    let zulu = sandbox.dir("outer/zulu");
    let alpha = sandbox.dir("outer/alpha");
    sandbox.config(&zulu, &[("game.exe", false)]);
    sandbox.config(&alpha, &[("game.exe", false)]);

    let answer = exe_from_folder(&outer, &Cancel::new()).expect("a folder search");
    let (folders, problems) = several_folders(answer);
    assert_eq!(folders, vec![alpha, zulu]);
    assert_eq!(problems, Vec::new());
}

#[test]
fn a_picked_folder_without_a_game_folder_says_so() {
    let sandbox = Sandbox::new();
    let outer = sandbox.dir("outer");
    sandbox.dir("outer/plain");
    sandbox.file("outer/plain/readme.txt", b"nothing here");

    let answer = exe_from_folder(&outer, &Cancel::new()).expect("a folder search");
    assert_eq!(no_game_folder(answer), Vec::new());
}

#[test]
fn the_game_folder_can_be_the_exes_own_folder() {
    let sandbox = Sandbox::new();
    let picked = sandbox.dir("picked");
    sandbox.config(&picked, &[("GAME.EXE", false)]);
    let exe = sandbox.file(picked.join("game.exe"), EXE);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.exe, exe);
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: picked,
            place: FolderPlace::ExeFolder
        }]
    );
    assert_eq!(answer.problems, Vec::new());
}

#[test]
fn the_game_folder_can_be_a_subfolder_of_the_exes_folder() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("picked/bin/game.exe", EXE);
    let sub = sandbox.dir("picked/bin/sub");
    sandbox.config(&sub, &[("game.exe", false)]);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: sub,
            place: FolderPlace::InSubfolder
        }]
    );
    assert_eq!(answer.problems, Vec::new());
}

#[test]
fn the_game_folder_can_be_the_folder_above_the_exe() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("picked/bin/game.exe", EXE);
    let above = sandbox.dir("picked");
    sandbox.config(&above, &[("game.exe", false)]);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        answer.looked_in,
        vec![
            sandbox.root().join("picked/bin"),
            above.clone(),
            sandbox.root().to_path_buf()
        ]
    );
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: above,
            place: FolderPlace::Above
        }]
    );
}

#[test]
fn the_game_folder_can_be_beside_the_exes_folder() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("picked/bin/game.exe", EXE);
    let beside = sandbox.dir("picked/side");
    sandbox.config(&beside, &[("game.exe", false)]);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: beside,
            place: FolderPlace::Beside
        }]
    );
}

#[test]
fn several_game_folders_for_one_exe_come_back_nearest_first() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("picked/bin/game.exe", EXE);
    let own = sandbox.dir("picked/bin");
    sandbox.config(&own, &[("game.exe", false)]);
    let sub = sandbox.dir("picked/bin/sub");
    sandbox.config(&sub, &[("game.exe", false)]);
    let above = sandbox.dir("picked");
    sandbox.config(&above, &[("game.exe", false)]);
    let beside = sandbox.dir("picked/side");
    sandbox.config(&beside, &[("game.exe", false)]);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        answer.found,
        vec![
            FoundFolder {
                path: own,
                place: FolderPlace::ExeFolder
            },
            FoundFolder {
                path: sub,
                place: FolderPlace::InSubfolder
            },
            FoundFolder {
                path: above,
                place: FolderPlace::Above
            },
            FoundFolder {
                path: beside,
                place: FolderPlace::Beside
            },
        ]
    );
}

#[test]
fn a_folder_whose_config_names_another_exe_does_not_count() {
    let sandbox = Sandbox::new();
    let picked = sandbox.dir("picked");
    sandbox.config(&picked, &[("other.exe", false)]);
    sandbox.file(picked.join("other.exe"), EXE);
    let exe = sandbox.file(picked.join("game.exe"), EXE);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.found, Vec::new());
}

#[test]
fn a_config_names_several_exes_and_skips_development_ones() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(
        &game,
        &[
            ("game.exe", false),
            ("dev.exe", true),
            ("helper.exe", false),
        ],
    );
    let game_exe = sandbox.file(game.join("game.exe"), EXE);
    sandbox.file(game.join("dev.exe"), EXE);
    let helper = sandbox.file(game.join("helper.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![
            FoundExe {
                path: game_exe,
                place: ExePlace::InFolder
            },
            FoundExe {
                path: helper,
                place: ExePlace::InFolder
            },
        ]
    );
    assert_eq!(
        look.wanted,
        vec!["game.exe".to_owned(), "helper.exe".to_owned()]
    );
}

#[test]
fn a_config_name_with_a_path_finds_the_name_below_the_game_folder_only() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(
        &game,
        &[("bin\\game.exe", false), ("../outside.exe", false)],
    );
    let inner = sandbox.file(game.join("bin/game.exe"), EXE);
    sandbox.file("picked/outside.exe", EXE);
    sandbox.file("picked/game.exe", EXE);
    sandbox.file("picked/side/game.exe", EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: inner,
            place: ExePlace::InSubfolder
        }]
    );
}

#[test]
fn a_broken_config_gives_a_reason() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    let mut broken = BOM.to_vec();
    broken.extend_from_slice(b"<Game><ExecutableList>");
    sandbox.file(game.join("MicrosoftGame.Config"), &broken);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (problem, problems) = config_problem(answer);
    assert!(matches!(problem, ConfigProblem::Xml(_)), "{problem:?}");
    assert_eq!(problems, Vec::new());

    sandbox.file(game.join("MicrosoftGame.Config"), b"no XML here at all");
    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (problem, _) = config_problem(answer);
    assert!(matches!(problem, ConfigProblem::Xml(_)), "{problem:?}");
}

#[test]
fn a_config_larger_than_one_megabyte_gives_a_reason() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.file(game.join("MicrosoftGame.Config"), &vec![b' '; 1_000_001]);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (problem, _) = config_problem(answer);
    assert_eq!(problem, ConfigProblem::TooLarge);
}

#[test]
fn matches_beyond_the_searched_places_are_not_returned() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    sandbox.file(game.join("one/two/three/game.exe"), EXE);
    sandbox.file("picked/side/deeper/game.exe", EXE);
    sandbox.file("game.exe", EXE);
    let one = sandbox.dir(game.join("one"));
    let two = sandbox.dir(game.join("one/two"));
    let picked = sandbox.dir("picked");
    let side = sandbox.dir("picked/side");

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(look.found, Vec::new());
    assert_eq!(look.looked_in, vec![game, one, two, picked, side]);
}

#[test]
fn game_folders_beyond_the_searched_places_are_not_returned() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("higher/picked/bin/game.exe", EXE);
    let deep = sandbox.dir("higher/picked/bin/sub/deeper");
    sandbox.config(&deep, &[("game.exe", false)]);
    sandbox.file("higher/picked/bin/sub/readme.txt", b"text");
    let beside_above = sandbox.dir("higher/other");
    sandbox.config(&beside_above, &[("game.exe", false)]);
    sandbox.config(sandbox.root(), &[("game.exe", false)]);
    let bin = sandbox.dir("higher/picked/bin");
    let sub = sandbox.dir("higher/picked/bin/sub");
    let picked = sandbox.dir("higher/picked");
    let higher = sandbox.dir("higher");

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.found, Vec::new());
    assert_eq!(answer.looked_in, vec![bin, sub, picked, higher]);
}

#[test]
fn a_path_name_counts_only_the_exe_it_names() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("picked/bin/game.exe", EXE);
    let above = sandbox.dir("picked");
    sandbox.config(&above, &[("bin\\game.exe", false)]);
    let side = sandbox.dir("picked/side");
    sandbox.config(&side, &[("bin\\game.exe", false)]);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: above,
            place: FolderPlace::Above
        }]
    );
}

#[test]
fn a_config_that_names_no_exe_finds_nothing() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[]);
    sandbox.file(game.join("game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (folder, _, look, _) = settled(answer);
    assert_eq!(folder, game);
    assert_eq!(look.wanted, Vec::<String>::new());
    assert_eq!(look.found, Vec::new());
}

#[test]
fn a_config_of_exactly_one_megabyte_is_read() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    let mut bytes = config_bytes(&[("game.exe", false)]);
    let padding = 1_000_000 - bytes.len() - "<!--".len() - "-->".len();
    bytes.extend_from_slice(b"<!--");
    bytes.extend(vec![b' '; padding]);
    bytes.extend_from_slice(b"-->");
    assert_eq!(bytes.len(), 1_000_000);
    sandbox.file(game.join("MicrosoftGame.Config"), &bytes);
    let exe = sandbox.file(game.join("game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
fn a_config_that_is_not_utf8_gives_a_reason() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.file(
        game.join("MicrosoftGame.Config"),
        b"\xFF\xFE<\0G\0a\0m\0e\0",
    );

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (problem, _) = config_problem(answer);
    assert_eq!(problem, ConfigProblem::NotUtf8);
}

#[test]
fn a_config_with_a_document_type_definition_gives_a_reason() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    let mut dtd = BOM.to_vec();
    dtd.extend_from_slice(
        b"<!DOCTYPE Game [<!ENTITY x \"y\">]><Game><ExecutableList><Executable Name=\"game.exe\"/></ExecutableList></Game>",
    );
    sandbox.file(game.join("MicrosoftGame.Config"), &dtd);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (problem, _) = config_problem(answer);
    assert_eq!(problem, ConfigProblem::DocumentType);
}

#[test]
fn a_config_without_a_byte_order_mark_is_read() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    let mut xml = config_bytes(&[("game.exe", false)]);
    xml.drain(..BOM.len());
    sandbox.file(game.join("MicrosoftGame.Config"), &xml);
    let exe = sandbox.file(game.join("game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
fn a_broken_config_below_the_pick_is_named_and_the_rest_is_searched() {
    let sandbox = Sandbox::new();
    let outer = sandbox.dir("outer");
    let broken = sandbox.dir("outer/first");
    let mut bytes = BOM.to_vec();
    bytes.extend_from_slice(b"<Game><ExecutableList>");
    sandbox.file(broken.join("MicrosoftGame.Config"), &bytes);
    let good = sandbox.dir("outer/second");
    sandbox.config(&good, &[("game.exe", false)]);
    let exe = sandbox.file(good.join("game.exe"), EXE);

    let answer = exe_from_folder(&outer, &Cancel::new()).expect("a folder search");
    let (folder, how, look, problems) = settled(answer);
    assert_eq!(folder, good);
    assert_eq!(how, GameFolderHow::Below);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].path, broken);
    assert!(matches!(
        problems[0].kind,
        ProblemKind::Config(ConfigProblem::Xml(_))
    ));
}

#[test]
fn a_broken_config_beside_the_picked_exe_is_named() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("picked/bin/game.exe", EXE);
    let above = sandbox.dir("picked");
    sandbox.config(&above, &[("game.exe", false)]);
    let broken = sandbox.dir("picked/bin/sub");
    let mut bytes = BOM.to_vec();
    bytes.extend_from_slice(b"<Game><ExecutableList>");
    sandbox.file(broken.join("MicrosoftGame.Config"), &bytes);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: above,
            place: FolderPlace::Above
        }]
    );
    assert_eq!(answer.problems.len(), 1);
    assert_eq!(answer.problems[0].path, broken);
    assert!(matches!(
        answer.problems[0].kind,
        ProblemKind::Config(ConfigProblem::Xml(_))
    ));
}

#[test]
fn a_link_out_of_the_searched_folders_is_not_followed() {
    let sandbox = Sandbox::new();
    let outside = sandbox.dir("outside");
    sandbox.config(&outside, &[("game.exe", false)]);
    let outside_exe = sandbox.file(outside.join("game.exe"), EXE);
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    make_link(&outside, game.join("linked"));
    make_link(&outside_exe, sandbox.root().join("picked/game.exe"));

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(look.found, Vec::new());
    assert_eq!(look.problems, Vec::new());
}

#[test]
fn a_config_that_is_a_link_is_not_followed() {
    let sandbox = Sandbox::new();
    let outside = sandbox.dir("outside");
    sandbox.config(&outside, &[("game.exe", false)]);
    let game = sandbox.dir("game");
    make_link(
        outside.join("MicrosoftGame.Config"),
        game.join("MicrosoftGame.Config"),
    );
    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    assert_eq!(no_game_folder(answer), Vec::new());

    let outer = sandbox.dir("outer");
    let below = sandbox.dir("outer/below");
    make_link(
        outside.join("MicrosoftGame.Config"),
        below.join("MicrosoftGame.Config"),
    );
    let answer = exe_from_folder(&outer, &Cancel::new()).expect("a folder search");
    assert_eq!(no_game_folder(answer), Vec::new());
}

#[test]
fn a_picked_folder_that_is_a_link_is_followed() {
    let sandbox = Sandbox::new();
    let real = sandbox.dir("real");
    sandbox.config(&real, &[("game.exe", false)]);
    let exe = sandbox.file(real.join("game.exe"), EXE);
    let link = sandbox.root().join("link");
    make_link(&real, &link);

    let answer = exe_from_folder(&link, &Cancel::new()).expect("a folder search");
    let (folder, how, look, _) = settled(answer);
    assert_eq!(folder, real);
    assert_eq!(how, GameFolderHow::Picked);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
fn a_picked_exe_that_is_a_link_is_followed() {
    let sandbox = Sandbox::new();
    let real = sandbox.dir("real");
    sandbox.config(&real, &[("game.exe", false)]);
    let exe = sandbox.file(real.join("game.exe"), EXE);
    let link = sandbox.root().join("picked.exe");
    make_link(&exe, &link);

    let answer = folder_from_exe(&link, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.exe, exe);
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: real,
            place: FolderPlace::ExeFolder
        }]
    );
}

/// SixStar's own program chosen as the game's exe is refused like any wrong file: itself, a link
/// to it or a copy with the very same bytes at another name; a copy with one other byte is not.
#[test]
fn sixstars_own_program_is_no_games_exe_through_a_link_or_a_copy() {
    let own = std::env::current_exe().expect("this test's own program");
    let sandbox = Sandbox::new();
    let picked = folder_from_exe(&own, &Cancel::new());
    assert!(
        matches!(&picked, Err(Stop::IsSixStar(path)) if path == &own),
        "{picked:?}"
    );
    // Another name of the same file: a link where the system has one, else a hard name.
    #[cfg(unix)]
    {
        let symlinked = sandbox.root().join("symlinked.exe");
        std::os::unix::fs::symlink(&own, &symlinked).expect("a link to this test's program");
        assert_eq!(
            folder_from_exe(&symlinked, &Cancel::new()),
            Err(Stop::IsSixStar(symlinked))
        );
    }
    #[cfg(windows)]
    {
        let linked = sandbox.root().join("linked.exe");
        if fs::hard_link(&own, &linked).is_ok() {
            assert_eq!(
                folder_from_exe(&linked, &Cancel::new()),
                Err(Stop::IsSixStar(linked))
            );
        }
    }
    // A copy with the same bytes at another name.
    let copied = sandbox.root().join("copied.exe");
    fs::copy(&own, &copied).expect("a copy of this test's program");
    assert_eq!(
        folder_from_exe(&copied, &Cancel::new()),
        Err(Stop::IsSixStar(copied.clone()))
    );
    // The same size with one other byte is no SixStar.
    let mut bytes = fs::read(&copied).expect("the copy's bytes");
    let last = bytes.last_mut().expect("a program has bytes");
    *last ^= 0xff;
    let changed = sandbox.root().join("changed.exe");
    fs::write(&changed, &bytes).expect("the changed copy");
    let picked = folder_from_exe(&changed, &Cancel::new());
    assert!(
        !matches!(picked, Err(Stop::IsSixStar(_))),
        "a different file called SixStar: {picked:?}"
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows takes a read right away only through an access list, which std cannot set"
)]
fn an_unreadable_folder_is_skipped_and_named() {
    if is_root() {
        eprintln!("skipped: a root user cannot be refused a permission");
        return;
    }
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("ok/game.exe"), EXE);
    let locked = Locked::new(sandbox.dir(game.join("locked")));

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InSubfolder
        }]
    );
    assert_eq!(
        look.problems,
        vec![Problem {
            path: locked.path.clone(),
            kind: ProblemKind::Folder(std::io::ErrorKind::PermissionDenied)
        }]
    );
    let ok = game.join("ok");
    let root = sandbox.root().to_path_buf();
    assert_eq!(look.looked_in, vec![game, ok, root]);
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows takes a read right away only through an access list, which std cannot set"
)]
fn an_unreadable_folder_around_a_picked_exe_is_skipped_and_named() {
    if is_root() {
        eprintln!("skipped: a root user cannot be refused a permission");
        return;
    }
    let sandbox = Sandbox::new();
    let exe = sandbox.file("picked/bin/game.exe", EXE);
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let locked = Locked::new(sandbox.dir("picked/locked"));

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: game.clone(),
            place: FolderPlace::Beside
        }]
    );
    assert_eq!(
        answer.problems,
        vec![Problem {
            path: locked.path.clone(),
            kind: ProblemKind::Folder(std::io::ErrorKind::PermissionDenied)
        }]
    );
    let root = sandbox.root().to_path_buf();
    assert_eq!(
        answer.looked_in,
        vec![root.join("picked/bin"), root.join("picked"), game, root]
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows takes a read right away only through an access list, which std cannot set"
)]
fn a_matching_exe_that_may_not_be_read_is_named() {
    if is_root() {
        eprintln!("skipped: a root user cannot be refused a permission");
        return;
    }
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = Locked::new(sandbox.file(game.join("game.exe"), EXE));
    let unreadable = Problem {
        path: exe.path.clone(),
        kind: ProblemKind::Exe(std::io::ErrorKind::PermissionDenied),
    };

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(look.found, Vec::new());
    assert_eq!(look.problems, vec![unreadable.clone()]);

    // A search that stops before it reads the exe's folder names it too: the
    // picked folder holds the game folder, a file and these, all of the limit.
    crowd(sandbox.root(), 19_998);
    let answer = exe_from_folder(sandbox.root(), &Cancel::new()).expect("a folder search");
    assert_eq!(answer.stopped, Some(StoppedEarly { folder: game }));
    let (_, _, look, _) = settled(answer);
    assert_eq!(look.found, Vec::new());
    assert_eq!(look.problems, vec![unreadable]);
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows takes a read right away only through an access list, which std cannot set"
)]
fn a_pick_that_may_not_be_read_says_so() {
    if is_root() {
        eprintln!("skipped: a root user cannot be refused a permission");
        return;
    }
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = Locked::new(sandbox.file("bin/game.exe", EXE));
    let game = Locked::new(game);

    let unreadable = |path: &Path| Stop::Unreadable {
        path: path.to_path_buf(),
        kind: std::io::ErrorKind::PermissionDenied,
    };
    assert_eq!(
        exe_from_folder(&game.path, &Cancel::new()),
        Err(unreadable(&game.path))
    );
    assert_eq!(
        folder_from_exe(&exe.path, &Cancel::new()),
        Err(unreadable(&exe.path))
    );
}

#[test]
fn the_search_stops_at_twenty_thousand_entries() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    crowd(&game, 19_997);

    // The game folder holds 19,998 entries and the folder above it two more.
    let answer = exe_from_folder(&game, &Cancel::new()).expect("the limit is exactly reached");
    assert_eq!(answer.stopped, None);
    fs::write(game.join("one-more"), b"").expect("write one more filler");
    let answer = exe_from_folder(&game, &Cancel::new()).expect("the limit is passed");
    let root = sandbox.root().to_path_buf();
    assert_eq!(answer.stopped, Some(StoppedEarly { folder: root }));
}

#[test]
fn a_stopped_search_answers_cancelled() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("game.exe"), EXE);
    let cancel = Cancel::new();
    cancel.stop();
    assert!(cancel.is_stopped());
    assert_eq!(exe_from_folder(&game, &cancel), Err(Stop::Cancelled));
    assert_eq!(folder_from_exe(&exe, &cancel), Err(Stop::Cancelled));
}

#[test]
#[cfg_attr(windows, ignore = "Windows makes no named pipe inside a folder")]
fn a_named_pipe_is_never_opened() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    named_pipe(&game.join("game.exe"));
    let picked = game;
    let answer = within(move || exe_from_folder(&picked, &Cancel::new()));
    let (_, _, look, _) = settled(answer.expect("a folder search"));
    assert_eq!(look.found, Vec::new());

    let exe = sandbox.file("picked/bin/game.exe", EXE);
    named_pipe(&sandbox.dir("picked/bin/sub").join("MicrosoftGame.Config"));
    let answer = within(move || folder_from_exe(&exe, &Cancel::new())).expect("an exe search");
    assert_eq!(answer.found, Vec::new());
    assert_eq!(answer.problems, Vec::new());
}

#[test]
#[cfg_attr(windows, ignore = "a Windows name cannot hold a double quote")]
fn spaces_and_non_ascii_letters_work() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("Gäme Földer");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("with space/game.exe"), EXE);
    let quoted = sandbox.file(game.join("o\"ps game/game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (folder, _, look, _) = settled(answer);
    assert_eq!(folder, game);
    assert_eq!(
        look.found,
        vec![
            FoundExe {
                path: quoted,
                place: ExePlace::InSubfolder
            },
            FoundExe {
                path: exe,
                place: ExePlace::InSubfolder
            },
        ]
    );
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "Linux and macOS refuse a percent sign, which the Wine start cannot pass on"
)]
fn a_windows_path_with_the_letters_cmd_reads_comes_back_exactly() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("100% & ^(Gäme)! Földer");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("%PATH% & co/game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (folder, _, look, problems) = settled(answer);
    assert_eq!(folder, game);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe.clone(),
            place: ExePlace::InSubfolder
        }]
    );
    assert_eq!(problems, Vec::new());

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.exe, exe);
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: game,
            place: FolderPlace::Above
        }]
    );
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "a macOS drive refuses a name that is not UTF-8"
)]
fn a_path_that_is_not_utf8_works() {
    let sandbox = Sandbox::new();
    let name = not_unicode(b"g\xFFme", &[0x67, 0xD800, 0x6D, 0x65]);
    let game = sandbox.dir(name);
    sandbox.config(&game, &[("game.exe", false)]);
    let sub = game.join(not_unicode(b"sub-\xFE", &[0x73, 0x75, 0x62, 0x2D, 0xDC00]));
    let exe = sandbox.file(sub.join("game.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (folder, _, look, _) = settled(answer);
    assert_eq!(folder, game);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InSubfolder
        }]
    );
}

#[test]
#[cfg_attr(windows, ignore = "a Windows name cannot hold a double quote")]
fn a_picked_path_with_a_double_quote_is_refused() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("quo\"te");
    let stopped = exe_from_folder(&game, &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refusal) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(
        refusal,
        Refused {
            path: game,
            character: Character::Quote
        }
    );
    assert!(refusal.to_string().contains("double quote"));
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the Windows start hands larp the path as wide argv, which passes a percent sign on"
)]
fn a_picked_path_with_a_percent_sign_is_refused() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("per%cent");
    let stopped =
        folder_from_exe(&game.join("game.exe"), &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refusal) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(refusal.character, Character::Percent);
    assert_eq!(refusal.path, game.join("game.exe"));
    assert!(refusal.to_string().contains("percent sign"));
}

#[test]
#[cfg_attr(windows, ignore = "a Windows name cannot hold a line break")]
fn a_picked_path_with_a_line_break_is_refused() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("line\nbreak");
    let stopped = exe_from_folder(&game, &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refusal) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(refusal.character, Character::LineBreak);
    assert!(refusal.to_string().contains("line break"));

    let carriage = sandbox.dir("carriage\rreturn");
    let stopped = exe_from_folder(&carriage, &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refusal) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(refusal.character, Character::LineBreak);
}

#[test]
#[cfg_attr(
    windows,
    ignore = "a Windows path holds a colon after its drive letter"
)]
fn a_picked_path_with_a_colon_is_refused() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("shots 12:30");
    let stopped = exe_from_folder(&game, &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refusal) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(
        refusal,
        Refused {
            path: game,
            character: Character::Colon
        }
    );

    let exe = sandbox.file("disk/a:b/game.exe", EXE);
    let stopped = folder_from_exe(&exe, &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refusal) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(refusal.character, Character::Colon);
    assert_eq!(refusal.path, exe);
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the Windows start hands larp the path as wide argv, which passes a percent sign on"
)]
fn a_link_whose_target_holds_a_refused_character_is_refused() {
    let sandbox = Sandbox::new();
    let target = sandbox.dir("per%cent");
    let link = sandbox.root().join("link");
    make_link(&target, &link);

    let stopped = exe_from_folder(&link, &Cancel::new()).expect_err("a refused target");
    let Stop::Refused(refusal) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(refusal.character, Character::Percent);
    assert_eq!(refusal.path, target);

    let exe_target = sandbox.file("per%cent/game.exe", EXE);
    let exe_link = sandbox.root().join("game-link.exe");
    make_link(&exe_target, &exe_link);
    let stopped = folder_from_exe(&exe_link, &Cancel::new()).expect_err("a refused target");
    let Stop::Refused(refusal) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(refusal.character, Character::Percent);
    assert_eq!(refusal.path, exe_target);
}

/// Every folder an exe can lie in, seen from `area`, whose `outer` folder holds
/// the game folder `outer/game`: the folder, the exe's place from a folder
/// pick, the game folder's place from an exe pick, and whether the pair is
/// found without counting the outer folder as one with the game folder.
const PLACES: [(&str, ExePlace, FolderPlace, bool); 8] = [
    (
        "outer/game",
        ExePlace::InFolder,
        FolderPlace::ExeFolder,
        true,
    ),
    (
        "outer/game/one",
        ExePlace::InSubfolder,
        FolderPlace::Above,
        true,
    ),
    (
        "outer/game/one/two",
        ExePlace::InSubfolderTwoLevels,
        FolderPlace::AboveTwoLevels,
        true,
    ),
    (
        "outer/side",
        ExePlace::BesideFolder,
        FolderPlace::Beside,
        true,
    ),
    (
        "outer",
        ExePlace::LooseBesideFolder,
        FolderPlace::InSubfolder,
        true,
    ),
    (
        "outer/side/two",
        ExePlace::InOuterFolderTwoLevels,
        FolderPlace::BesideAbove,
        false,
    ),
    (
        "patch",
        ExePlace::BesideOuterFolder,
        FolderPlace::UnpackedBeside,
        false,
    ),
    (
        "",
        ExePlace::LooseBesideOuterFolder,
        FolderPlace::UnpackedInSubfolder,
        false,
    ),
];

/// The exes and the game folder a pick of each kind finds, all from one layout.
fn picks(
    game: &Path,
    outer: &Path,
    exe: &Path,
) -> (Vec<FoundExe>, Vec<FoundExe>, Vec<FoundFolder>) {
    let from_game = exe_from_folder(game, &Cancel::new()).expect("a game folder pick");
    let (folder, how, from_game, _) = settled(from_game);
    assert_eq!((folder.as_path(), how), (game, GameFolderHow::Picked));
    let from_outer = exe_from_folder(outer, &Cancel::new()).expect("an outer folder pick");
    let (folder, how, from_outer, _) = settled(from_outer);
    assert_eq!((folder.as_path(), how), (game, GameFolderHow::Below));
    let from_exe = folder_from_exe(exe, &Cancel::new()).expect("an exe pick");
    (from_game.found, from_outer.found, from_exe.found)
}

#[test]
fn every_place_is_searched_around_both_folders_of_an_unpacked_game() {
    // The outer folder's name, whether it holds a file too, and whether the two
    // folders are one place.
    let outers = [
        ("game", true, true),
        ("GAME", true, true),
        ("game", false, true),
        ("archive", false, true),
        ("archive", true, false),
    ];
    for (outer_name, holds_a_file, is_one_place) in outers {
        for (folder, exe_place, folder_place, always) in PLACES {
            let is_in_outer = folder.starts_with("outer") && !folder.starts_with("outer/game");
            if outer_name == "archive" && !holds_a_file && is_in_outer {
                // The exe itself ends "holds nothing else".
                continue;
            }
            let sandbox = Sandbox::new();
            let area = sandbox.dir("area");
            sandbox.file("area/readme.txt", b"text");
            let outer = sandbox.dir(area.join(outer_name));
            let game = sandbox.dir(outer.join("game"));
            sandbox.config(&game, &[("game.exe", false)]);
            if holds_a_file {
                sandbox.file(outer.join("readme.txt"), b"text");
            }
            let place = match folder.strip_prefix("outer") {
                Some(inside) => outer.join(inside.trim_start_matches('/')),
                None => area.join(folder),
            };
            let exe = sandbox.file(place.join("game.exe"), EXE);

            let case = format!("{outer_name} (file: {holds_a_file}), exe in {folder:?}");
            let (from_game, from_outer, from_exe) = picks(&game, &outer, &exe);
            let found_exe = vec![FoundExe {
                path: exe,
                place: exe_place,
            }];
            assert_eq!(from_outer, found_exe, "outer folder picked, {case}");
            if always || is_one_place {
                assert_eq!(from_game, found_exe, "game folder picked, {case}");
                let found_folder = vec![FoundFolder {
                    path: game,
                    place: folder_place,
                }];
                assert_eq!(from_exe, found_folder, "exe picked, {case}");
            } else {
                assert_eq!(from_game, Vec::new(), "game folder picked, {case}");
                assert_eq!(from_exe, Vec::new(), "exe picked, {case}");
            }
        }
    }
}

#[test]
fn exes_around_both_folders_come_back_nearest_first_and_each_folder_once() {
    let sandbox = Sandbox::new();
    let area = sandbox.dir("area");
    let outer = sandbox.dir("area/game");
    let game = sandbox.dir("area/game/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let loose = sandbox.file("area/game.exe", EXE);
    let patch = sandbox.file("area/patch/game.exe", EXE);
    let deep = sandbox.file("area/game/side/two/game.exe", EXE);
    let side = sandbox.file("area/game/side/game.exe", EXE);

    for picked in [&outer, &game] {
        let answer = exe_from_folder(picked, &Cancel::new()).expect("a folder search");
        let (folder, _, look, problems) = settled(answer);
        assert_eq!(folder, game);
        assert_eq!(problems, Vec::new());
        assert_eq!(look.problems, Vec::new());
        assert_eq!(
            look.found,
            vec![
                FoundExe {
                    path: side.clone(),
                    place: ExePlace::BesideFolder
                },
                FoundExe {
                    path: deep.clone(),
                    place: ExePlace::InOuterFolderTwoLevels
                },
                FoundExe {
                    path: patch.clone(),
                    place: ExePlace::BesideOuterFolder
                },
                FoundExe {
                    path: loose.clone(),
                    place: ExePlace::LooseBesideOuterFolder
                },
            ]
        );
        assert_eq!(
            look.looked_in,
            vec![
                game.clone(),
                outer.clone(),
                area.join("game/side"),
                area.join("game/side/two"),
                area.clone(),
                area.join("patch"),
            ]
        );
    }
}

#[test]
fn game_folders_around_one_exe_come_back_nearest_first_with_unpacked_ones() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("higher/above/bin/game.exe", EXE);
    let higher = sandbox.dir("higher");
    let places = [
        ("higher/above/bin/sub/sub", FolderPlace::UnpackedInSubfolder),
        ("higher/above/side/side", FolderPlace::UnpackedBeside),
        ("higher/higher", FolderPlace::BesideAbove),
    ];
    let mut expected = vec![FoundFolder {
        path: higher.clone(),
        place: FolderPlace::AboveTwoLevels,
    }];
    sandbox.config(&higher, &[("game.exe", false)]);
    for (folder, place) in places {
        let path = sandbox.dir(folder);
        sandbox.config(&path, &[("game.exe", false)]);
        expected.push(FoundFolder { path, place });
    }

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.found, expected);
}

#[test]
fn an_unpacked_folder_that_is_a_link_is_not_followed() {
    let sandbox = Sandbox::new();
    let outside = sandbox.dir("outside");
    sandbox.config(&outside, &[("game.exe", false)]);
    let exe = sandbox.file("area/patch/game.exe", EXE);
    let unpacked = sandbox.dir("area/unpacked");
    make_link(&outside, unpacked.join("unpacked"));

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.found, Vec::new());
}

#[test]
fn several_game_folders_inside_an_outer_folder_are_offered() {
    // A picked folder over a wrapper named like the game: a second copy inside the wrapper is
    // offered too, never one of the two silently.
    let sandbox = Sandbox::new();
    let picked = sandbox.dir("Downloads");
    let wrapper = sandbox.dir("Downloads/Game");
    let one = sandbox.dir(wrapper.join("Game"));
    let two = sandbox.dir(wrapper.join("Game (1)"));
    sandbox.config(&one, &[("game.exe", false)]);
    // The second copy spells its config in other letters, as a drive that ignores case writes.
    sandbox.file(
        two.join("microsoftgame.config"),
        &config_bytes(&[("game.exe", false)]),
    );
    let answer = exe_from_folder(&picked, &Cancel::new()).expect("a folder search");
    let (folders, problems) = several_folders(answer);
    assert_eq!(folders, vec![one, two]);
    assert_eq!(problems, Vec::new());
}

#[test]
fn exes_around_a_picked_folder_over_a_wrapped_game_are_found_only_within_its_places() {
    let sandbox = Sandbox::new();
    let picked = sandbox.dir("Downloads");
    sandbox.dir("Downloads/Game");
    let game = sandbox.dir("Downloads/Game/Game");
    sandbox.config(&game, &[("game.exe", false)]);
    let inside = sandbox.file(game.join("game.exe"), EXE);
    let two_down = sandbox.file(picked.join("side/two/game.exe"), EXE);
    let beside = sandbox.file(sandbox.root().join("patch/game.exe"), EXE);
    let loose_beside = sandbox.file(sandbox.root().join("game.exe"), EXE);
    // Beyond the places the search may look: three levels down in the picked folder, a level
    // down in a folder beside it, and loose two levels above it.
    sandbox.file(picked.join("side/two/three/game.exe"), EXE);
    sandbox.file(sandbox.root().join("patch/deeper/game.exe"), EXE);
    sandbox.file(sandbox.root().parent().unwrap().join("game.exe"), EXE);

    let answer = exe_from_folder(&picked, &Cancel::new()).expect("a folder search");
    let (folder, how, look, problems) = settled(answer);
    assert_eq!(
        (folder.as_path(), how),
        (game.as_path(), GameFolderHow::Below)
    );
    assert_eq!(problems, Vec::new());
    assert_eq!(
        look.found,
        vec![
            FoundExe {
                path: inside,
                place: ExePlace::InFolder
            },
            FoundExe {
                path: two_down,
                place: ExePlace::InOuterFolderTwoLevels
            },
            FoundExe {
                path: beside,
                place: ExePlace::BesideOuterFolder
            },
            FoundExe {
                path: loose_beside,
                place: ExePlace::LooseBesideOuterFolder
            },
        ]
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "a Windows path holds a colon after its drive letter"
)]
fn a_found_game_folder_or_exe_with_a_colon_is_refused_where_it_is_found() {
    let sandbox = Sandbox::new();
    let picked = sandbox.dir("Downloads");
    let bad = sandbox.dir("Downloads/Bad:Dir");
    sandbox.config(&bad, &[("game.exe", false)]);
    let stopped = exe_from_folder(&picked, &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refused) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(
        refused,
        Refused {
            path: bad,
            character: Character::Colon
        }
    );

    // One level further down inside an outer folder: refused where it is found too.
    let sandbox = Sandbox::new();
    let picked = sandbox.dir("Other");
    let bad = sandbox.dir("Other/Game/Bad:Game");
    sandbox.config(&bad, &[("game.exe", false)]);
    let stopped = exe_from_folder(&picked, &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refused) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(
        refused,
        Refused {
            path: bad,
            character: Character::Colon
        }
    );

    // A found exe whose own path holds a colon.
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game:bad.exe", false)]);
    let bad = sandbox.file(game.join("game:bad.exe"), EXE);
    let stopped = exe_from_folder(&game, &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refused) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(
        refused,
        Refused {
            path: bad,
            character: Character::Colon
        }
    );

    // A picked link whose target holds the colon: the refusal names the target.
    let sandbox = Sandbox::new();
    let target = sandbox.dir("disk:1/shots");
    let link = sandbox.root().join("shots");
    make_link(&target, &link);
    let stopped = exe_from_folder(&link, &Cancel::new()).expect_err("a refused target");
    let Stop::Refused(refused) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(
        refused,
        Refused {
            path: target,
            character: Character::Colon
        }
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "a Windows path holds a colon after its drive letter"
)]
fn a_found_folder_with_a_colon_is_refused_from_an_exe_pick() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("Downloads/game.exe", EXE);
    let bad = sandbox.dir("Downloads/Bad:Dir");
    sandbox.config(&bad, &[("game.exe", false)]);
    let stopped = folder_from_exe(&exe, &Cancel::new()).expect_err("a refused pick");
    let Stop::Refused(refused) = stopped else {
        panic!("expected a refusal, got {stopped:?}");
    };
    assert_eq!(
        refused,
        Refused {
            path: bad,
            character: Character::Colon
        }
    );
}

#[test]
fn a_picked_folder_finds_a_game_folder_unpacked_two_levels_down() {
    // The outer folder's name, whether it holds another file, and whether a
    // file manager wrote beside the inner folder: only a folder of the game's
    // own name or one that holds nothing else counts as its outer folder.
    let layouts: [(&str, &[&str], bool); 5] = [
        ("Game", &[], true),
        ("Game", &["readme.txt"], true),
        ("archive", &[], true),
        ("archive", &[".directory", ".DS_Store", "desktop.ini"], true),
        ("archive", &["readme.txt"], false),
    ];
    for (outer_name, beside, found) in layouts {
        let sandbox = Sandbox::new();
        let picked = sandbox.dir("Downloads");
        let outer = sandbox.dir(picked.join(outer_name));
        let game = sandbox.dir(outer.join("Game"));
        sandbox.config(&game, &[("game.exe", false)]);
        for name in beside {
            sandbox.file(outer.join(name), b"text");
        }
        let exe = sandbox.file(game.join("game.exe"), EXE);

        let case = format!("{outer_name} with {beside:?}");
        let answer = exe_from_folder(&picked, &Cancel::new()).expect("a folder search");
        if found {
            let (folder, how, look, problems) = settled(answer);
            assert_eq!(folder, game, "picked Downloads, {case}");
            assert_eq!(how, GameFolderHow::Below, "picked Downloads, {case}");
            assert_eq!(
                look.found,
                vec![FoundExe {
                    path: exe,
                    place: ExePlace::InFolder
                }],
                "picked Downloads, {case}"
            );
            assert_eq!(problems, Vec::new(), "{case}");
        } else {
            assert_eq!(answer.outcome, FolderOutcome::NotAGameFolder, "{case}");
        }
    }
}

#[test]
fn exes_around_a_wrapped_game_two_levels_down_are_found_from_every_pick() {
    let sandbox = Sandbox::new();
    let picked = sandbox.dir("Downloads");
    let outer = sandbox.dir("Downloads/Game");
    let game = sandbox.dir("Downloads/Game/Game");
    sandbox.config(&game, &[("game.exe", false)]);
    let inside = sandbox.file(game.join("game.exe"), EXE);
    let beside = sandbox.file(outer.join("side/game.exe"), EXE);
    let loose_in_outer = sandbox.file(outer.join("game.exe"), EXE);
    let deep_in_outer = sandbox.file(outer.join("side/two/game.exe"), EXE);
    let beside_outer = sandbox.file(picked.join("patch/game.exe"), EXE);
    let loose_beside_outer = sandbox.file(picked.join("game.exe"), EXE);

    let answer = exe_from_folder(&picked, &Cancel::new()).expect("a folder search");
    let (folder, how, look, problems) = settled(answer);
    assert_eq!(
        (folder.as_path(), how),
        (game.as_path(), GameFolderHow::Below)
    );
    assert_eq!(problems, Vec::new());
    assert_eq!(
        look.found,
        vec![
            FoundExe {
                path: inside.clone(),
                place: ExePlace::InFolder
            },
            FoundExe {
                path: beside,
                place: ExePlace::BesideFolder
            },
            FoundExe {
                path: loose_in_outer.clone(),
                place: ExePlace::LooseBesideFolder
            },
            FoundExe {
                path: deep_in_outer,
                place: ExePlace::InOuterFolderTwoLevels
            },
            FoundExe {
                path: beside_outer.clone(),
                place: ExePlace::BesideOuterFolder
            },
            FoundExe {
                path: loose_beside_outer.clone(),
                place: ExePlace::LooseBesideOuterFolder
            },
        ]
    );

    let found_from_exe = |exe: &Path| {
        let answer = folder_from_exe(exe, &Cancel::new()).expect("an exe search");
        answer.found
    };
    let expected = |place| {
        vec![FoundFolder {
            path: game.clone(),
            place,
        }]
    };
    assert_eq!(found_from_exe(&inside), expected(FolderPlace::ExeFolder));
    assert_eq!(
        found_from_exe(&loose_in_outer),
        expected(FolderPlace::InSubfolder)
    );
    assert_eq!(
        found_from_exe(&beside_outer),
        expected(FolderPlace::UnpackedBeside)
    );
    assert_eq!(
        found_from_exe(&loose_beside_outer),
        expected(FolderPlace::UnpackedInSubfolder)
    );
}

#[test]
fn several_game_folders_two_levels_down_come_back_in_order() {
    let sandbox = Sandbox::new();
    let games = sandbox.dir("Games");
    let flat = sandbox.dir("Games/flat");
    let wrapped_one = sandbox.dir("Games/one/one");
    let wrapped_two = sandbox.dir("Games/two/two");
    for folder in [&flat, &wrapped_one, &wrapped_two] {
        sandbox.config(folder, &[("game.exe", false)]);
    }
    let answer = exe_from_folder(&games, &Cancel::new()).expect("a folder search");
    let (folders, problems) = several_folders(answer);
    assert_eq!(folders, vec![flat, wrapped_one, wrapped_two]);
    assert_eq!(problems, Vec::new());

    let mixed = sandbox.dir("Other");
    let wrapped = sandbox.dir("Other/Game/Game");
    let older = sandbox.dir("Other/Older");
    for folder in [&wrapped, &older] {
        sandbox.config(folder, &[("game.exe", false)]);
    }
    let answer = exe_from_folder(&mixed, &Cancel::new()).expect("a folder search");
    let (folders, _) = several_folders(answer);
    assert_eq!(folders, vec![wrapped, older]);
}

#[test]
fn the_search_for_a_wrapped_game_stops_at_the_entry_limit() {
    let sandbox = Sandbox::new();
    let picked = sandbox.dir("Downloads");
    let crowded = sandbox.dir("Downloads/a-crowded");
    let wrapped = sandbox.dir("Downloads/z-game/game");
    sandbox.config(&wrapped, &[("game.exe", false)]);
    crowd(&crowded, 20_001);

    let answer = exe_from_folder(&picked, &Cancel::new()).expect("a stopped search");
    assert_eq!(answer.outcome, FolderOutcome::NotAGameFolder);
    assert_eq!(answer.stopped, Some(StoppedEarly { folder: crowded }));
}

#[test]
fn the_search_for_a_wrapped_game_follows_no_link_out() {
    let sandbox = Sandbox::new();
    let outside = sandbox.dir("outside");
    sandbox.config(&outside, &[("game.exe", false)]);
    let exe = sandbox.file(outside.join("game.exe"), EXE);

    // A link at the second level, where the game folder would lie.
    let picked = sandbox.dir("Downloads");
    sandbox.dir("Downloads/Game");
    make_link(&outside, picked.join("Game/Game"));
    let answer = exe_from_folder(&picked, &Cancel::new()).expect("a folder search");
    assert_eq!(answer.outcome, FolderOutcome::NotAGameFolder);
    assert_eq!(answer.stopped, None);

    // A link at the first level, where the outer folder would lie.
    let picked = sandbox.dir("Other");
    sandbox.dir("Other/archive");
    make_link(&outside, picked.join("archive/Game"));
    let answer = exe_from_folder(&picked, &Cancel::new()).expect("a folder search");
    assert_eq!(answer.outcome, FolderOutcome::NotAGameFolder);
    assert_eq!(answer.stopped, None);

    // Choosing the game itself still works.
    let answer = exe_from_folder(&outside, &Cancel::new()).expect("a folder search");
    let (folder, _, look, _) = settled(answer);
    assert_eq!(folder, outside);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
fn both_picks_agree_for_every_config_name() {
    // A config name, the exe's name on disk, and whether the name counts below
    // the game folder and elsewhere.
    let names = [
        ("game.exe", "game.exe", true, true),
        ("Game.EXE", "gAME.exe", true, true),
        ("gäme.exe", "GÄME.exe", true, true),
        ("bin\\game.exe", "game.exe", true, false),
        ("BIN/Game.exe", "game.EXE", true, false),
        ("one\\two\\GAME.exe", "game.exe", true, false),
        ("..\\game.exe", "game.exe", true, false),
        ("../../game.exe", "game.exe", true, false),
        ("C:\\games\\game.exe", "game.exe", true, false),
        ("/opt/game.exe", "game.exe", true, false),
        (".\\game.exe", "game.exe", true, false),
        ("other.exe", "game.exe", false, false),
        ("game.exe\\", "game.exe", false, false),
        ("", "game.exe", false, false),
    ];
    for (name, on_disk, below, elsewhere) in names {
        for (folder, exe_place, folder_place, _) in PLACES {
            let sandbox = Sandbox::new();
            let area = sandbox.dir("area");
            let outer = sandbox.dir("area/game");
            let game = sandbox.dir("area/game/game");
            sandbox.config(&game, &[(name, false)]);
            let place = match folder.strip_prefix("outer") {
                Some(inside) => outer.join(inside.trim_start_matches('/')),
                None => area.join(folder),
            };
            let exe = sandbox.file(place.join(on_disk), EXE);

            let case = format!("config {name:?}, {on_disk:?} in {folder:?}");
            let counts = if folder.starts_with("outer/game") {
                below
            } else {
                elsewhere
            };
            let (from_game, from_outer, from_exe) = picks(&game, &outer, &exe);
            let (exes, folders) = if counts {
                (
                    vec![FoundExe {
                        path: exe,
                        place: exe_place,
                    }],
                    vec![FoundFolder {
                        path: game,
                        place: folder_place,
                    }],
                )
            } else {
                (Vec::new(), Vec::new())
            };
            assert_eq!(from_game, exes, "game folder picked, {case}");
            assert_eq!(from_outer, exes, "outer folder picked, {case}");
            assert_eq!(from_exe, folders, "exe picked, {case}");
        }
    }
}

#[test]
fn a_crowded_folder_beside_does_not_lose_the_exe() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("game.exe"), EXE);
    // Not the config's spelling, so that only reading the folder finds it.
    let loose = sandbox.file("picked/GAME.exe", EXE);
    let crowded = sandbox.dir("picked/crowded");
    crowd(&crowded, 20_001);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    assert_eq!(answer.stopped, Some(StoppedEarly { folder: crowded }));
    let (_, _, look, _) = settled(answer);
    assert_eq!(look.wanted, vec!["game.exe".to_owned()]);
    assert_eq!(
        look.found,
        vec![
            FoundExe {
                path: exe,
                place: ExePlace::InFolder
            },
            FoundExe {
                path: loose,
                place: ExePlace::LooseBesideFolder
            },
        ]
    );
    let picked = sandbox.dir("picked");
    assert_eq!(look.looked_in, vec![game, picked]);
}

#[test]
fn a_crowded_folder_does_not_hide_the_exe_of_one_beside_it() {
    // The crowded folder, the exe's folder after it in every order a search
    // could use, and the exe's place.
    let layouts = [
        ("crowded", "zulu", ExePlace::BesideOuterFolder),
        ("game/crowded", "game/zulu", ExePlace::BesideFolder),
        ("game/game/crowded", "game/game/zulu", ExePlace::InSubfolder),
    ];
    for (crowded, folder, place) in layouts {
        let sandbox = Sandbox::new();
        let area = sandbox.dir("area");
        let outer = sandbox.dir("area/game");
        let game = sandbox.dir("area/game/game");
        sandbox.config(&game, &[("game.exe", false)]);
        let exe = sandbox.file(area.join(folder).join("game.exe"), EXE);
        crowd(&sandbox.dir(area.join(crowded)), 20_001);

        let case = format!("crowded {crowded:?}, exe in {folder:?}");
        let (from_game, from_outer, from_exe) = picks(&game, &outer, &exe);
        let found = vec![FoundExe { path: exe, place }];
        assert_eq!(from_game, found, "game folder picked, {case}");
        assert_eq!(from_outer, found, "outer folder picked, {case}");
        let folders: Vec<PathBuf> = from_exe.into_iter().map(|folder| folder.path).collect();
        assert_eq!(folders, vec![game], "exe picked, {case}");
    }
}

#[test]
fn a_crowded_folder_above_does_not_lose_the_exe() {
    let sandbox = Sandbox::new();
    let downloads = sandbox.dir("downloads");
    let game = sandbox.dir("downloads/game/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file("downloads/game/patch/game.exe", EXE);
    let loose = sandbox.file("downloads/game.exe", EXE);
    crowd(&downloads, 20_001);

    for picked in [&game, &sandbox.dir("downloads/game")] {
        let answer = exe_from_folder(picked, &Cancel::new()).expect("a folder search");
        let folder = downloads.clone();
        assert_eq!(answer.stopped, Some(StoppedEarly { folder }));
        let (_, _, look, _) = settled(answer);
        assert_eq!(
            look.found,
            vec![
                FoundExe {
                    path: exe.clone(),
                    place: ExePlace::BesideFolder
                },
                FoundExe {
                    path: loose.clone(),
                    place: ExePlace::LooseBesideOuterFolder
                },
            ]
        );
    }
}

#[test]
fn a_crowded_picked_folder_still_finds_the_game_below_it() {
    let sandbox = Sandbox::new();
    let downloads = sandbox.dir("downloads");
    let game = sandbox.dir("downloads/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file("downloads/game/game.exe", EXE);
    // Each folder holds fewer entries than the limit, all of them more.
    for index in 0..20 {
        crowd(&sandbox.dir(format!("downloads/crowded-{index:02}")), 1_001);
    }

    let answer = exe_from_folder(&downloads, &Cancel::new()).expect("a folder search");
    let folder = downloads.join("crowded-19");
    assert_eq!(answer.stopped, Some(StoppedEarly { folder }));
    let (folder, how, look, _) = settled(answer);
    assert_eq!((folder, how), (game, GameFolderHow::Below));
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe,
            place: ExePlace::InFolder
        }]
    );
}

#[test]
fn a_search_that_stopped_early_without_a_match_says_what_it_looked_for() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let crowded = sandbox.dir("picked/crowded");
    crowd(&crowded, 20_001);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let stopped = answer.stopped.clone().expect("the search stopped early");
    assert_eq!(stopped.folder, crowded);
    assert_eq!(
        stopped.to_string(),
        format!(
            "too many files here: the search stopped after 20000 entries, at {}",
            crowded.display()
        )
    );
    let (_, _, look, _) = settled(answer);
    assert_eq!(look.wanted, vec!["game.exe".to_owned()]);
    assert_eq!(look.found, Vec::new());

    let plain = sandbox.dir("plain");
    crowd(&plain, 20_001);
    let answer = exe_from_folder(&plain, &Cancel::new()).expect("a folder search");
    assert_eq!(answer.stopped, Some(StoppedEarly { folder: plain }));
    assert_eq!(no_game_folder(answer), Vec::new());
}

#[test]
fn a_crowded_folder_does_not_lose_the_game_folder() {
    let sandbox = Sandbox::new();
    let picked = sandbox.dir("picked");
    let exe = sandbox.file("picked/bin/game.exe", EXE);
    let own = sandbox.dir("picked/bin");
    sandbox.config(&own, &[("game.exe", false)]);
    // It comes after the crowded folder in every order a search could use.
    let later = sandbox.dir("picked/zulu");
    sandbox.config(&later, &[("game.exe", false)]);
    let unpacked = sandbox.dir("picked/zulu-two/zulu-two");
    sandbox.config(&unpacked, &[("game.exe", false)]);
    let crowded = sandbox.dir("picked/crowded");
    crowd(&crowded, 20_001);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.exe, exe);
    assert_eq!(answer.stopped, Some(StoppedEarly { folder: crowded }));
    assert_eq!(
        answer.found,
        vec![
            FoundFolder {
                path: own.clone(),
                place: FolderPlace::ExeFolder
            },
            FoundFolder {
                path: later,
                place: FolderPlace::Beside
            },
            FoundFolder {
                path: unpacked,
                place: FolderPlace::UnpackedBeside
            },
        ]
    );
    assert_eq!(answer.looked_in, vec![own, picked]);
}

#[test]
fn a_crowded_folder_above_does_not_lose_the_game_folder() {
    let sandbox = Sandbox::new();
    let downloads = sandbox.dir("downloads");
    let exe = sandbox.file("downloads/game/game.exe", EXE);
    let own = sandbox.dir("downloads/game");
    sandbox.config(&own, &[("game.exe", false)]);
    crowd(&downloads, 20_001);

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.stopped, Some(StoppedEarly { folder: downloads }));
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: own,
            place: FolderPlace::ExeFolder
        }]
    );
}

/// Builds `picked/exe/game.exe` with 3,000 folders beside its own, each with a
/// config of 1 MB, which takes a search many times longer than half a second.
/// A file takes at most 1,024 names on Windows, so every 1,000 folders share
/// one copy.
fn slow_folders(sandbox: &Sandbox) -> (PathBuf, PathBuf) {
    let exe = sandbox.file("picked/exe/game.exe", EXE);
    let mut xml = b"<Game>".to_vec();
    xml.extend(b"<a/>".repeat(249_000));
    xml.extend_from_slice(
        b"<ExecutableList><Executable Name=\"game.exe\"/></ExecutableList></Game>",
    );
    for copy in 0..3 {
        let config = sandbox.file(format!("config-{copy}"), &xml);
        for index in copy * 1_000..(copy + 1) * 1_000 {
            let folder = sandbox.dir(format!("picked/{index:04}"));
            fs::hard_link(&config, folder.join("MicrosoftGame.Config")).expect("share the config");
        }
    }
    (sandbox.dir("picked"), exe)
}

/// Runs `search` on a thread until it has opened a folder, stops it, and gives
/// back its answer and how many folders it opened after the stop. What is
/// measured is what the search itself decides: a stopped search opens at most
/// one more folder, the one it had already passed the check for. How long the
/// runner takes to schedule the search or its answer is not measured.
fn stopped_while_running<T: Send + 'static>(
    search: impl FnOnce(&Cancel) -> T + Send + 'static,
) -> (T, usize) {
    let cancel = Cancel::new();
    let (sender, receiver) = std::sync::mpsc::channel();
    let handle = cancel.clone();
    std::thread::spawn(move || {
        let answer = search(&handle);
        if let Err(error) = sender.send(answer) {
            eprintln!("the test's receiver is gone: {error}");
        }
    });
    let deadline = Instant::now() + Duration::from_mins(1);
    while cancel.folders_opened() == 0 {
        assert!(
            Instant::now() < deadline,
            "the search never opened a folder"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    cancel.stop();
    let answer = receiver
        .recv_timeout(Duration::from_mins(1))
        .expect("the search ends after its stop");
    (answer, cancel.folders_opened_after_stop())
}

/// A search stopped while it runs answers cancelled and opens at most one more folder, the one
/// it had already passed the check for; the runner's scheduling does not enter into it.
#[test]
fn a_running_folder_search_stops_within_half_a_second() {
    let sandbox = Sandbox::new();
    let (picked, _) = slow_folders(&sandbox);
    let (answer, after) = stopped_while_running(move |cancel| exe_from_folder(&picked, cancel));
    assert_eq!(answer, Err(Stop::Cancelled));
    assert!(after <= 1, "the stopped search opened {after} more folders");
}

/// As the folder search's test, from a picked exe.
#[test]
fn a_running_exe_search_stops_within_half_a_second() {
    let sandbox = Sandbox::new();
    let (_, exe) = slow_folders(&sandbox);
    let (answer, after) = stopped_while_running(move |cancel| folder_from_exe(&exe, cancel));
    assert_eq!(answer, Err(Stop::Cancelled));
    assert!(after <= 1, "the stopped search opened {after} more folders");
}

#[test]
fn a_pick_that_is_no_program_gives_its_own_reason() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("game.exe", false)]);
    let folder = sandbox.dir(game.join("one/game.exe"));
    let empty = sandbox.file(game.join("two/game.exe"), b"");
    let text = sandbox.file(game.join("three/game.exe"), b"no program");
    let short = sandbox.file(game.join("four/game.exe"), b"M");

    #[cfg_attr(
        windows,
        expect(unused_mut, reason = "only Unix adds the named pipe's case")
    )]
    let mut cases = vec![
        (folder.clone(), Stop::ExeIsFolder(folder)),
        (empty.clone(), Stop::ExeIsEmpty(empty)),
        (text.clone(), Stop::NotAProgram(text)),
        (short.clone(), Stop::NotAProgram(short)),
    ];
    // Windows makes no named pipe inside a folder.
    #[cfg(unix)]
    {
        let pipe = sandbox.dir(game.join("five")).join("game.exe");
        named_pipe(&pipe);
        cases.push((pipe.clone(), Stop::NotAProgram(pipe)));
    }
    for (picked, reason) in cases {
        let answer = within(move || folder_from_exe(&picked, &Cancel::new()));
        assert_eq!(answer, Err(reason));
    }
}

#[test]
fn a_file_picked_as_the_game_folder_gives_its_own_reason() {
    let sandbox = Sandbox::new();
    let config = sandbox.config("game", &[("game.exe", false)]);
    let exe = sandbox.file("game/game.exe", EXE);
    for file in [config, exe] {
        let answer = exe_from_folder(&file, &Cancel::new());
        assert_eq!(answer, Err(Stop::NotAFolder(file)));
    }
}

/// Names the folder a test works on when it runs itself again with one folder
/// mounted a second time.
const MOUNTED: &str = "SIXSTAR_FIND_MOUNTED";

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "only Linux lets a plain user mount a folder a second time"
)]
fn one_folder_under_two_names_comes_back_once() {
    const ITSELF: &str = "one_folder_under_two_names_comes_back_once";
    if let Some(area) = std::env::var_os(MOUNTED).map(PathBuf::from) {
        let exe = area.join("picked/patch/game.exe");
        // The exe in the folder has two names too, one of them beside it.
        let found_from = |folder: &Path| {
            vec![
                FoundExe {
                    path: folder.join("game.exe"),
                    place: ExePlace::InFolder,
                },
                FoundExe {
                    path: exe.clone(),
                    place: ExePlace::BesideFolder,
                },
            ]
        };
        let game = area.join("picked/game");
        let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
        let (_, _, look, _) = settled(answer);
        assert_eq!(look.found, found_from(&game));

        let answer = exe_from_folder(&area.join("picked"), &Cancel::new());
        let (folder, how, look, _) = settled(answer.expect("a folder search"));
        assert_eq!(
            (&folder, how),
            (&area.join("picked/alias"), GameFolderHow::Below)
        );
        assert_eq!(look.found, found_from(&folder));
        let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
        assert_eq!(
            answer.found,
            vec![FoundFolder {
                path: folder.clone(),
                place: FolderPlace::Beside
            }]
        );
        assert_eq!(
            answer.looked_in,
            vec![area.join("picked/patch"), area.join("picked"), folder, area]
        );
        return;
    }

    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    sandbox.file("picked/game/game.exe", EXE);
    sandbox.file("picked/patch/game.exe", EXE);
    let alias = sandbox.dir("picked/alias");
    let may_mount = Command::new("unshare")
        .args(["--user", "--map-root-user", "--mount", "true"])
        .status()
        .is_ok_and(|status| status.success());
    if !may_mount {
        eprintln!("skipped: this system lets no plain user mount a folder twice");
        return;
    }
    let output = Command::new("unshare")
        .args(["--user", "--map-root-user", "--mount", "sh", "-c"])
        .arg("mount --bind \"$1\" \"$2\" && exec \"$3\" --exact \"$4\" --nocapture")
        .arg("sh")
        .args([&game, &alias])
        .arg(std::env::current_exe().expect("the test's own path"))
        .arg(ITSELF)
        .env(MOUNTED, sandbox.root())
        .output()
        .expect("run the test again");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && text.contains("1 passed"),
        "{text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "a Windows junction needs no privilege; Linux mounts a folder twice in the test before"
)]
fn a_folder_reached_through_a_junction_comes_back_once() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    sandbox.file("picked/game/game.exe", EXE);
    let picked = sandbox.root().join("picked");
    let alias = picked.join("alias");
    #[cfg(windows)]
    junction::create(&game, &alias).expect("make a junction");

    for picked in [&game, &alias] {
        let answer = exe_from_folder(picked, &Cancel::new()).expect("a folder search");
        let (folder, how, look, _) = settled(answer);
        assert_eq!((folder, how), (game.clone(), GameFolderHow::Picked));
        assert_eq!(
            look.found,
            vec![FoundExe {
                path: game.join("game.exe"),
                place: ExePlace::InFolder
            }]
        );
    }
    let answer = exe_from_folder(&picked, &Cancel::new()).expect("a folder search");
    let (folder, how, look, problems) = settled(answer);
    assert_eq!((folder, how), (game.clone(), GameFolderHow::Below));
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: game.join("game.exe"),
            place: ExePlace::InFolder
        }]
    );
    assert_eq!(problems, Vec::new());
}

#[test]
fn a_config_is_found_in_any_letter_case() {
    let config = config_bytes(&[("game.exe", false)]);
    for name in [
        "microsoftgame.config",
        "MICROSOFTGAME.CONFIG",
        "MicrosoftGame.config",
    ] {
        let sandbox = Sandbox::new();
        let game = sandbox.dir("picked/game");
        sandbox.file(game.join(name), &config);
        let exe = sandbox.file("picked/side/game.exe", EXE);
        let (from_game, from_outer, from_exe) = picks(&game, &sandbox.dir("picked"), &exe);
        let found = vec![FoundExe {
            path: exe,
            place: ExePlace::BesideFolder,
        }];
        assert_eq!(from_game, found, "{name}");
        assert_eq!(from_outer, found, "{name}");
        assert_eq!(
            from_exe,
            vec![FoundFolder {
                path: game.clone(),
                place: FolderPlace::Beside
            }],
            "{name}"
        );

        // A second game folder is never hidden by the spelling of its config.
        let second = sandbox.dir("picked/second");
        sandbox.config(&second, &[("game.exe", false)]);
        let answer = exe_from_folder(&sandbox.dir("picked"), &Cancel::new());
        let (folders, _) = several_folders(answer.expect("a folder search"));
        assert_eq!(folders, vec![game, second], "{name}");
    }
}

/// Every way a config can break XML's rules, around one sound `Executable`.
const BROKEN: [(&str, &str); 41] = [
    ("two roots", "<Game>LIST</Game><Game/>"),
    ("two empty roots", "<Game/><Game/>"),
    ("no root", "<!-- nothing -->"),
    ("text after the root", "<Game>LIST</Game>tail"),
    ("text before the root", "head<Game>LIST</Game>"),
    ("wide space after the root", "<Game>LIST</Game>\u{A0}"),
    ("CDATA after the root", "<Game>LIST</Game><![CDATA[x]]>"),
    ("reference after the root", "<Game>LIST</Game>&amp;"),
    ("root not closed", "<Game>LIST"),
    ("wrong closing tag", "<Game>LIST</Gamr>"),
    ("closing tag alone", "<Game>LIST</Game></Game>"),
    ("closing tag with more", "<Game>LIST</Game a=\"1\">"),
    ("tag cut off", "<Game>LIST</Game"),
    ("attribute without quotes", "<Game v=1>LIST</Game>"),
    ("attribute without a value", "<Game v>LIST</Game>"),
    (
        "attribute's quote not closed",
        "<Game>LIST<a v=\"1></a></Game>",
    ),
    ("attribute twice", "<Game v=\"1\" v=\"2\">LIST</Game>"),
    ("attributes not apart", "<Game v=\"1\"w=\"2\">LIST</Game>"),
    ("attribute name", "<Game 1v=\"1\">LIST</Game>"),
    ("< in an attribute", "<Game v=\"<\">LIST</Game>"),
    ("bare & in an attribute", "<Game v=\"a & b\">LIST</Game>"),
    ("entity in an attribute", "<Game v=\"&nope;\">LIST</Game>"),
    ("number in an attribute", "<Game v=\"&#1;\">LIST</Game>"),
    ("slash inside a tag", "<Game>LIST<a / ></a></Game>"),
    ("element name with a digit", "<1Game>LIST</1Game>"),
    ("element name with a sign", "<Game>LIST<a!b/></Game>"),
    ("element without a name", "<Game>LIST< a/></Game>"),
    ("entity in text", "<Game>&nope;LIST</Game>"),
    ("bare & in text", "<Game>a & bLIST</Game>"),
    ("number in text", "<Game>&#xFFFF;LIST</Game>"),
    ("]]> in text", "<Game>a ]]> bLIST</Game>"),
    ("control character", "<Game>\u{1}LIST</Game>"),
    ("-- in a comment", "<Game><!-- a -- b -->LIST</Game>"),
    ("comment not closed", "<Game>LIST</Game><!-- a"),
    (
        "declaration not first",
        "<Game>LIST</Game><?xml version=\"1.0\"?>",
    ),
    (
        "declaration without a version",
        "<?xml encoding=\"utf-8\"?><Game>LIST</Game>",
    ),
    (
        "declaration's version",
        "<?xml version=\"1.\"?><Game>LIST</Game>",
    ),
    (
        "declaration's encoding",
        "<?xml version=\"1.0\" encoding=\"8-utf\"?><Game>LIST</Game>",
    ),
    (
        "declaration's order",
        "<?xml version=\"1.0\" standalone=\"no\" encoding=\"utf-8\"?><Game>LIST</Game>",
    ),
    ("instruction without a name", "<Game><? a?>LIST</Game>"),
    (
        "instruction named like a declaration",
        "<?XML a?><Game>LIST</Game>",
    ),
];

const LIST: &str = "<ExecutableList><Executable Name=\"game.exe\"/></ExecutableList>";

#[test]
fn a_config_broken_anywhere_gives_a_reason() {
    for (what, xml) in BROKEN {
        let sandbox = Sandbox::new();
        let game = sandbox.dir("picked/game");
        let xml = xml.replace("LIST", LIST);
        sandbox.file(game.join("MicrosoftGame.Config"), xml.as_bytes());
        let exe = sandbox.file("picked/bin/game.exe", EXE);

        let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
        let FolderOutcome::Config(ConfigProblem::Xml(reason)) = answer.outcome else {
            panic!("{what}: expected a reason, got {:?}", answer.outcome);
        };
        assert_ne!(reason, "", "{what}");
        let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
        assert_eq!(answer.found, Vec::new(), "{what}");
        assert_eq!(
            answer.problems,
            vec![Problem {
                path: game,
                kind: ProblemKind::Config(ConfigProblem::Xml(reason))
            }],
            "{what}"
        );
    }
}

#[test]
fn unusual_but_sound_xml_is_read() {
    let sound = [
        "<Game>LIST</Game>\n<!-- a - b -->\n<?note x?>\n",
        "<?xml version='1.0' encoding='utf-8' standalone='yes' ?><Game>LIST</Game >",
        "<?xml-stylesheet href='a'?><Game xmlns:a = 'b' a:c=\"it's > that\">LIST</Game>",
        "<Game>&lt;&gt;&amp;&apos;&quot;&#65;&#x42; ]] ><![CDATA[ <&]] ]]>LIST</Game>",
        "<Spiel größe='1' a-b.c_1=''>LIST<Ähre/></Spiel>",
        "<Game v='&lt;&amp;&#10;'\n\tw='2'>LIST</Game>",
    ];
    for xml in sound {
        let sandbox = Sandbox::new();
        let game = sandbox.dir("game");
        let xml = xml.replace("LIST", LIST);
        sandbox.file(game.join("MicrosoftGame.Config"), xml.as_bytes());
        let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
        let (_, _, look, _) = settled(answer);
        assert_eq!(look.wanted, vec!["game.exe".to_owned()], "{xml}");
    }
}

#[test]
fn every_spelling_of_development_only_is_skipped() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    let xml = "<Game><ExecutableList>\
        <Executable Name=\"a.exe\" IsDevOnly=\"1\"/>\
        <Executable IsDevOnly=\"true\" Name=\"b.exe\"/>\
        <Executable Name=\"c.exe\" IsDevOnly=\"True\"></Executable>\
        <Executable Name=\"game.exe\" IsDevOnly=\"0\"/>\
        <Executable Name=\"d.exe\" IsDevOnly=\"false\"/>\
        <Executable Name=\"e.exe\"/>\
        </ExecutableList></Game>";
    sandbox.file(game.join("MicrosoftGame.Config"), xml.as_bytes());

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(look.wanted, vec!["game.exe", "d.exe", "e.exe"]);
}

#[test]
fn a_config_of_nothing_but_attributes_or_names_is_read_in_time() {
    let mut attributes = String::from("<Game><ExecutableList><Executable Name=\"game.exe\"");
    for index in 0..80_000 {
        write!(attributes, " a{index}=\"\"").expect("write to a string");
    }
    attributes.push_str("/></ExecutableList></Game>");
    let mut names = String::from("<Game><ExecutableList>");
    for index in 0..30_000 {
        write!(names, "<Executable Name=\"{index}\"/>").expect("write to a string");
    }
    names.push_str("<Executable Name=\"game.exe\"/></ExecutableList></Game>");

    for xml in [attributes, names] {
        assert!(xml.len() <= 1_000_000, "{} bytes", xml.len());
        let sandbox = Sandbox::new();
        let game = sandbox.dir("game");
        sandbox.file(game.join("MicrosoftGame.Config"), xml.as_bytes());
        let exe = sandbox.file(game.join("game.exe"), EXE);
        crowd(&game, 10_000);
        let answer = within(move || exe_from_folder(&game, &Cancel::new()));
        let (_, _, look, _) = settled(answer.expect("a folder search"));
        assert_eq!(
            look.found,
            vec![FoundExe {
                path: exe,
                place: ExePlace::InFolder
            }]
        );
    }
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "only Windows spells one path with either slash and in any case"
)]
fn a_windows_pick_comes_back_spelled_as_the_folder_is() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("Game Folder");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("Game.exe"), EXE);
    let text = |path: &Path| path.to_str().expect("a test path is text").to_owned();
    // The sandbox's folders were made in these letters, the rest of the path
    // comes from `canonicalize`.
    let stored = |path: &Path| PathBuf::from(text(path).replace('/', "\\"));
    let typed = |path: &Path| PathBuf::from(text(path).replace('\\', "/").to_lowercase());

    let answer = exe_from_folder(&typed(&game), &Cancel::new()).expect("a folder search");
    let (folder, _, look, _) = settled(answer);
    assert_eq!(folder.as_os_str(), stored(&game).as_os_str());
    let found: Vec<_> = look.found.iter().map(|exe| exe.path.as_os_str()).collect();
    assert_eq!(found, vec![stored(&exe).as_os_str()]);

    let answer = folder_from_exe(&typed(&exe), &Cancel::new()).expect("an exe search");
    assert_eq!(answer.exe.as_os_str(), stored(&exe).as_os_str());
    let found: Vec<_> = answer
        .found
        .iter()
        .map(|game| game.path.as_os_str())
        .collect();
    assert_eq!(found, vec![stored(&game).as_os_str()]);
}

/// Marks a file offline, as a cloud drive marks one whose bytes it keeps.
fn mark_offline(path: &Path) {
    let status = Command::new("attrib")
        .arg("+O")
        .arg(path)
        .status()
        .expect("run attrib");
    assert!(status.success(), "attrib failed");
}

#[test]
#[cfg_attr(not(windows), ignore = "only Windows marks a file offline")]
fn a_file_windows_keeps_offline_is_skipped_and_named() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("picked/game");
    sandbox.config(&game, &[("game.exe", false)]);
    let exe = sandbox.file(game.join("game.exe"), EXE);
    mark_offline(&exe);
    let offline = std::io::ErrorKind::WouldBlock;

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    assert_eq!(look.found, Vec::new());
    assert_eq!(
        look.problems,
        vec![Problem {
            path: exe.clone(),
            kind: ProblemKind::Exe(offline)
        }]
    );
    assert_eq!(
        folder_from_exe(&exe, &Cancel::new()),
        Err(Stop::Unreadable {
            path: exe,
            kind: offline
        })
    );

    let side = sandbox.dir("other/side");
    mark_offline(&sandbox.config(&side, &[("game.exe", false)]));
    let exe = sandbox.file("other/bin/game.exe", EXE);
    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(answer.found, Vec::new());
    assert_eq!(
        answer.problems,
        vec![Problem {
            path: side,
            kind: ProblemKind::Config(ConfigProblem::Unreadable(offline))
        }]
    );
}

#[test]
fn a_name_stored_decomposed_matches_its_composed_form_on_macos_alone() {
    let sandbox = Sandbox::new();
    let game = sandbox.dir("game");
    sandbox.config(&game, &[("caf\u{e9}.exe", false)]);
    let exe = sandbox.file(game.join("cafe\u{301}.exe"), EXE);

    let answer = exe_from_folder(&game, &Cancel::new()).expect("a folder search");
    let (_, _, look, _) = settled(answer);
    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    if cfg!(target_os = "macos") {
        assert_eq!(
            look.found,
            vec![FoundExe {
                path: exe,
                place: ExePlace::InFolder
            }]
        );
        assert_eq!(
            answer.found,
            vec![FoundFolder {
                path: game,
                place: FolderPlace::ExeFolder
            }]
        );
    } else {
        assert_eq!(look.found, Vec::new());
        assert_eq!(answer.found, Vec::new());
    }
}

#[test]
fn a_drive_root_picked_as_the_game_folder_is_searched() {
    let sandbox = Sandbox::new();
    let root = sandbox
        .root()
        .ancestors()
        .last()
        .expect("a full path has a root");
    let answer = exe_from_folder(root, &Cancel::new()).expect("a folder search");
    no_game_folder(answer);
}

/// A disk image of the test's own, attached in `/Volumes` and detached when
/// the test ends.
struct Drive {
    volume: PathBuf,
}

impl Drive {
    fn attach(sandbox: &Sandbox) -> Self {
        let name = format!(
            "sixstar-find-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let image = sandbox.top.join(format!("{name}.dmg"));
        let made = Command::new("hdiutil")
            .args([
                "create", "-size", "8m", "-fs", "HFS+", "-layout", "NONE", "-volname",
            ])
            .arg(&name)
            .arg(&image)
            .status()
            .expect("run hdiutil create");
        assert!(made.success(), "hdiutil create failed");
        let attached = Command::new("hdiutil")
            .args(["attach", "-nobrowse", "-noverify", "-noautoopen"])
            .arg(&image)
            .status()
            .expect("run hdiutil attach");
        assert!(attached.success(), "hdiutil attach failed");
        let volume = Path::new("/Volumes").join(name);
        assert!(volume.is_dir(), "{} is not there", volume.display());
        Self { volume }
    }
}

impl Drop for Drive {
    fn drop(&mut self) {
        let detached = Command::new("hdiutil")
            .args(["detach", "-force"])
            .arg(&self.volume)
            .status();
        if !detached.is_ok_and(|status| status.success()) {
            eprintln!("{} was not detached", self.volume.display());
        }
    }
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "only macOS mounts every drive in /Volumes"
)]
fn a_game_at_a_drives_root_in_volumes_is_searched_on_that_drive_alone() {
    let sandbox = Sandbox::new();
    let drive = Drive::attach(&sandbox);
    let volume = &drive.volume;
    sandbox.config(volume, &[("game.exe", false)]);
    let exe = sandbox.file(volume.join("game.exe"), EXE);
    let off_the_drive = |paths: Vec<PathBuf>| -> Vec<PathBuf> {
        paths
            .into_iter()
            .filter(|path| !path.starts_with(volume))
            .collect()
    };

    let answer = exe_from_folder(volume, &Cancel::new()).expect("a folder search");
    let (folder, _, look, problems) = settled(answer);
    assert_eq!(&folder, volume);
    assert_eq!(
        look.found,
        vec![FoundExe {
            path: exe.clone(),
            place: ExePlace::InFolder
        }]
    );
    let read = look.problems.into_iter().chain(problems);
    let mut searched = look.looked_in;
    searched.extend(read.map(|problem| problem.path));
    assert_eq!(off_the_drive(searched), Vec::<PathBuf>::new());

    let answer = folder_from_exe(&exe, &Cancel::new()).expect("an exe search");
    assert_eq!(
        answer.found,
        vec![FoundFolder {
            path: volume.clone(),
            place: FolderPlace::ExeFolder
        }]
    );
    let mut searched = answer.looked_in;
    searched.extend(answer.problems.into_iter().map(|problem| problem.path));
    assert_eq!(off_the_drive(searched), Vec::<PathBuf>::new());
}
