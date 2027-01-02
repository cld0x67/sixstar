use std::env;
use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use rustix::fs::RenameFlags;
use rustix::io::Errno;

use super::{Fixture, SetupError, prepare_build};
use crate::engine::builds::Installed;
use crate::engine::fetch::Cancel;
use crate::engine::mods::publish::fault::{self, Point};
use crate::engine::mods::{self, Store, Tools};
use crate::engine::setup::clear_prepared;
use crate::engine::state::{DataFolder, Folders, State};

const BOTH: RenameFlags = RenameFlags::NOREPLACE.union(RenameFlags::EXCHANGE);
const MODES: [RenameFlags; 4] = [
    RenameFlags::empty(),
    RenameFlags::NOREPLACE,
    RenameFlags::EXCHANGE,
    BOTH,
];
/// The source of the build `plane`, whose folder is named after it.
const PLANE: [u8; 32] = [1; 32];

#[test]
fn first_play_and_reuse_do_not_require_rename_flags() {
    for flags in MODES {
        let fixture = Fixture::new("first-without-swap");
        let files = fixture.files();
        fault::deny(flags, Errno::INVAL);
        for _ in 0..2 {
            let ready = fixture.prepare(&files, &mut Vec::new()).unwrap();
            assert_eq!(
                ready.larp_exe,
                fixture
                    .data
                    .join("tools/.setup/larp/v1+3.4.22/bin/larp.exe")
            );
            assert_eq!(fs::read(&ready.larp_exe).unwrap(), b"larp v1");
            assert_eq!(
                fs::read(ready.larp_exe.with_file_name("SDL3.dll")).unwrap(),
                b"controllers"
            );
            assert_eq!(
                fs::symlink_metadata(ready.larp_exe.with_file_name("mods"))
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::NotFound
            );
        }
        assert_eq!(fault::hits(), flags & RenameFlags::NOREPLACE);
        let root = fixture.scratch.0.as_path();
        let data = claim(root);
        for build in builds(&data) {
            let first = start(&data, &build);
            assert_eq!(start(&data, &build), first);
            assert_eq!(fault::hits(), flags & RenameFlags::NOREPLACE);
            let newer = root.join("other");
            fs::create_dir_all(&newer).unwrap();
            fs::write(newer.join("SDL3.dll"), b"new").unwrap();
            fault::deny(flags, Errno::NOSYS);
            let again = prepare_build(&data, &build, &newer).unwrap();
            assert_eq!(again, first);
            assert_eq!(fs::read(again.with_file_name("SDL3.dll")).unwrap(), b"new");
            assert_eq!(fault::hits(), refused_by_a_swap(flags));
        }
    }
}

/// A swap asks for the exchange first and, only when the drive has none, for the vacant name.
fn refused_by_a_swap(missing: RenameFlags) -> RenameFlags {
    if missing.contains(RenameFlags::EXCHANGE) {
        missing
    } else {
        RenameFlags::empty()
    }
}

fn claim(root: &Path) -> DataFolder {
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("data"),
    })
    .unwrap();
    state.settings_mut().game_folder = Some(root.join("original"));
    state.settings_mut().game_exe = Some(root.join("original/start.exe"));
    state.judge().unwrap()
}

fn builds(data: &DataFolder) -> [Installed; 2] {
    let tools = data.path().join("tools");
    let controller = tools.join("SDL3.dll");
    let fresh = !controller.try_exists().unwrap();
    if fresh {
        fs::create_dir_all(&tools).unwrap();
        fs::write(controller, b"controller").unwrap();
    }
    [
        (PLANE, "plane", "flat.exe"),
        ([2; 32], "prism", "bin/deep.exe"),
    ]
    .map(|(source, id, exe)| {
        let root = tools.join(id);
        if fresh {
            let path = root.join(exe);
            fs::create_dir_all(path.with_file_name("mods")).unwrap();
            fs::write(&path, id).unwrap();
            fs::write(path.with_file_name("mods/base.dll"), b"base").unwrap();
        }
        Installed {
            source: source.into(),
            sha256: [0; 32].into(),
            id: id.into(),
            root,
            executable: exe.into(),
            version: "v1".into(),
            published: 1,
            fraction: String::new(),
            damaged: false,
            rules: crate::engine::list::Rules::default(),
            direct3d: None,
            engine: crate::engine::list::Engine::Larp,
        }
    })
}

fn start(data: &DataFolder, build: &Installed) -> PathBuf {
    let exe = prepare_build(data, build, &data.path().join("tools")).unwrap();
    // Without the link that can stand at `tools`.
    let tools = data.path().join("tools").canonicalize().unwrap();
    assert_eq!(
        exe,
        tools
            .join(".setup/makers")
            .join(build.source.to_string())
            .join("v1")
            .join(&build.executable)
    );
    assert_eq!(fs::read(&exe).unwrap(), build.id.as_bytes());
    assert_eq!(
        fs::read(exe.with_file_name("SDL3.dll")).unwrap(),
        b"controller"
    );
    assert_eq!(
        fs::read(exe.with_file_name("mods/base.dll")).unwrap(),
        b"base"
    );
    exe
}

fn import(root: &Path, data: &DataFolder) -> Store {
    let source = root.join("bundle");
    fs::create_dir_all(source.join("cfg")).unwrap();
    fs::write(source.join("extra.asi"), b"code").unwrap();
    fs::write(source.join("cfg/color"), b"cyan").unwrap();
    mods::inspect(&source)
        .unwrap()
        .import(data, &Cancel::default())
        .unwrap()
}

fn observe(data: &DataFolder, builds: &[Installed], store: &Store, enabled: bool) {
    assert_eq!(&Store::read(data.path()).unwrap(), store);
    if let Some(item) = store.installed().first() {
        assert_eq!(item.enabled(), enabled);
        let package = item.folder(data);
        assert_eq!(fs::read(package.join("extra.asi")).unwrap(), b"code");
        assert_eq!(fs::read(package.join("cfg/color")).unwrap(), b"cyan");
    }
    for build in builds {
        let view = start(data, build).with_file_name("mods");
        let names = names(&view);
        if enabled {
            assert_eq!(names, ["base.dll", "cfg", "extra.asi"]);
            assert_eq!(fs::read(view.join("extra.asi")).unwrap(), b"code");
            assert_eq!(fs::read(view.join("cfg/color")).unwrap(), b"cyan");
        } else {
            assert_eq!(names, ["base.dll"]);
        }
    }
}

#[test]
fn both_layouts_follow_every_switch_with_either_flag_missing() {
    for flags in MODES {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let builds = builds(&data);
        fault::deny(flags, Errno::NOTSUP);
        observe(&data, &builds, &Store::default(), false);
        assert_eq!(fault::hits(), flags & RenameFlags::NOREPLACE);
        let on = import(&root, &data);
        assert_eq!(fault::hits(), flags & RenameFlags::NOREPLACE);
        let swap = refused_by_a_swap(flags);
        observe(&data, &builds, &on, true);
        assert_eq!(fault::hits(), swap);
        let off = mods::set_enabled(&data, &on.installed()[0], false).unwrap();
        assert_eq!(fault::hits(), swap);
        observe(&data, &builds, &off, false);
        assert_eq!(fault::hits(), swap);
        assert_eq!(
            mods::set_enabled(&data, &off.installed()[0], true).unwrap(),
            on
        );
        assert_eq!(fault::hits(), swap);
        observe(&data, &builds, &on, true);
        assert_eq!(fault::hits(), swap);
        let empty = mods::remove(&data, &on.installed()[0]).unwrap();
        assert_eq!(empty, Store::default());
        assert_eq!(fault::hits(), swap);
        observe(&data, &builds, &empty, false);
        assert_eq!(fault::hits(), swap);
        assert!(!on.installed()[0].folder(&data).try_exists().unwrap());
        assert_eq!(
            names(&data.path().join("tools/.mods")),
            [".established", "current"]
        );
        for (build, exe) in builds.iter().zip(["flat.exe", "deep.exe"]) {
            let beside = start(&data, build).parent().unwrap().to_owned();
            assert_eq!(names(&beside), ["SDL3.dll", exe, "mods"]);
        }
    }
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_unstable();
    names
}

/// A build whose release brings no mods of its own.
fn bare(data: &DataFolder) -> Installed {
    let root = data.path().join("tools/bare");
    if !root.try_exists().unwrap() {
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("lone.exe"), b"bare").unwrap();
    }
    Installed {
        source: [3; 32].into(),
        sha256: [0; 32].into(),
        id: "bare".into(),
        root,
        executable: "lone.exe".into(),
        version: "v1".into(),
        published: 1,
        fraction: String::new(),
        damaged: false,
        rules: crate::engine::list::Rules::default(),
        direct3d: None,
        engine: crate::engine::list::Engine::Larp,
    }
}

fn start_bare(data: &DataFolder) -> PathBuf {
    let exe = prepare_build(data, &bare(data), &data.path().join("tools")).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"bare");
    exe.with_file_name("mods")
}

/// A build whose release brings mods at its top, above the executable's folder.
fn above(data: &DataFolder) -> Installed {
    let root = data.path().join("tools/above");
    for (name, bytes) in [("bin/low.exe", b"low"), ("mods/top.dll", b"top")] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    Installed {
        source: [5; 32].into(),
        id: "above".into(),
        root,
        executable: "bin/low.exe".into(),
        ..bare(data)
    }
}

/// The `mods` folder at the top of that build's start folder.
fn start_above(data: &DataFolder) -> PathBuf {
    let exe = prepare_build(data, &above(data), &data.path().join("tools")).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"low");
    exe.ancestors().nth(2).unwrap().join("mods")
}

#[test]
fn a_kill_while_the_link_at_the_top_becomes_a_folder_leaves_the_releases_mods_there() {
    for point in [
        Point::Noted,
        Point::Pending,
        Point::Detached,
        Point::Reserved,
        Point::Linked,
        Point::Committed,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        {
            let data = claim(&root);
            builds(&data);
            let view = start_above(&data);
            fs::remove_dir_all(&view).unwrap();
            symlink(data.path().join("tools/above/mods"), &view).unwrap();
        }
        interrupted(&root, "above", point);
        for _ in 0..2 {
            let view = start_above(&claim(&root));
            assert!(!view.is_symlink(), "{point:?}");
            assert_eq!(
                loaded(&view),
                [("top.dll".to_owned(), b"top".to_vec())],
                "{point:?}"
            );
        }
    }
}

/// Between the two steps of a switch a start folder lies beside its place, and the note of the
/// switch alone says so. A removal of the build keeps both while something of the person's is in
/// there, for the next start to put it back.
#[test]
fn a_removal_keeps_the_note_of_a_cut_off_switch_with_the_folder_it_names() {
    for has_note in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        {
            let data = claim(&root);
            start(&data, &builds(&data)[1]);
            fs::create_dir_all(root.join("new")).unwrap();
            fs::write(root.join("new/SDL3.dll"), b"new").unwrap();
        }
        interrupted(&root, "replace", Point::Detached);
        let folder = root.join("data/tools/.setup/makers").join("02".repeat(32));
        assert!(!folder.join("v1").exists());
        if has_note {
            let aside = folder.join(only(&folder, ".prior-"));
            fs::write(aside.join("note.txt"), b"mine").unwrap();
        }
        clear_prepared(&folder, Path::new("bin/deep.exe"), None).unwrap();
        assert_eq!(folder.join(".v1.pending").exists(), has_note);
        assert_eq!(folder.exists(), has_note);

        let data = claim(&root);
        for _ in 0..2 {
            start(&data, &builds(&data)[1]);
            let note = fs::read(folder.join("v1/note.txt")).ok();
            assert_eq!(note.as_deref(), has_note.then_some(&b"mine"[..]));
        }
    }
}

/// Every file below the loading view, by its name there.
fn loaded(view: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found: Vec<_> = fs::read_dir(view)
        .unwrap()
        .map(|entry| entry.unwrap())
        .flat_map(|entry| {
            let name = entry.file_name().into_string().unwrap();
            if entry.path().is_dir() {
                loaded(&entry.path())
                    .into_iter()
                    .map(|(file, bytes)| (format!("{name}/{file}"), bytes))
                    .collect()
            } else {
                vec![(name, fs::read(entry.path()).unwrap())]
            }
        })
        .collect();
    found.sort_unstable();
    found
}

fn bundle() -> Vec<(String, Vec<u8>)> {
    vec![
        ("cfg/color".into(), b"cyan".to_vec()),
        ("extra.asi".into(), b"code".to_vec()),
    ]
}

#[test]
fn a_layout_without_mods_of_its_own_gains_one_link_and_follows_every_switch() {
    for flags in MODES {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        builds(&data);
        fault::deny(flags, Errno::INVAL);
        assert_eq!(
            fs::symlink_metadata(start_bare(&data)).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        assert_eq!(fault::hits(), flags & RenameFlags::NOREPLACE);
        let on = import(&root, &data);
        assert_eq!(fault::hits(), flags & RenameFlags::NOREPLACE);
        let view = start_bare(&data);
        assert_eq!(fault::hits(), flags & RenameFlags::NOREPLACE);
        assert_eq!(fs::read_link(&view).unwrap(), root.join("data/game/mods"));
        assert_eq!(loaded(&view), bundle());
        let off = mods::set_enabled(&data, &on.installed()[0], false).unwrap();
        assert_eq!(fault::hits(), refused_by_a_swap(flags));
        assert_eq!(loaded(&start_bare(&data)), []);
        mods::set_enabled(&data, &off.installed()[0], true).unwrap();
        assert_eq!(loaded(&start_bare(&data)), bundle());
        mods::remove(&data, &on.installed()[0]).unwrap();
        assert_eq!(loaded(&start_bare(&data)), []);
    }
}

#[test]
fn a_kill_while_the_first_link_is_placed_still_loads_every_enabled_file() {
    for point in [
        Point::Noted,
        Point::Pending,
        Point::Linked,
        Point::Committed,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let before = {
            let data = claim(&root);
            builds(&data);
            start_bare(&data);
            import(&root, &data)
        };
        interrupted(&root, "bare", point);
        for _ in 0..2 {
            let data = claim(&root);
            assert_eq!(Store::read(data.path()).unwrap(), before);
            assert_eq!(loaded(&start_bare(&data)), bundle());
        }
    }
}

#[test]
fn a_data_folder_moved_by_hand_gets_its_links_anew() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let first = root.join("first");
    let second = root.join("second");
    for folder in [&first, &second] {
        fs::create_dir_all(folder).unwrap();
    }
    let before = {
        let data = claim(&first);
        let on = import(&first, &data);
        observe(&data, &builds(&data), &on, true);
        on
    };
    fs::rename(first.join("data"), second.join("data")).unwrap();
    let data = claim(&second);
    let builds = builds(&data);
    for _ in 0..2 {
        observe(&data, &builds, &before, true);
    }
    let folder = data
        .path()
        .join("tools/.setup/makers")
        .join("01".repeat(32));
    assert_eq!(names(&folder), ["v1"]);
    // The same name in a folder that is no data folder is not this launcher's link.
    let exe = folder.join("v1/flat.exe");
    let other = root.join("flat.exe");
    fs::write(&other, b"other").unwrap();
    fs::remove_file(&exe).unwrap();
    symlink(&other, &exe).unwrap();
    assert!(matches!(
        prepare_build(&data, &builds[0], &data.path().join("tools")),
        Err(SetupError::Mods(mods::Error::Prepared(path))) if path == folder.join("v1")
    ));
    assert_eq!(fs::read_link(&exe).unwrap(), other);
}

/// A build installed again under its version lies in the other folder of that version, and its maker
/// can have packed it anew: the start folder follows with the enabled mods beside the executable.
#[test]
fn a_build_installed_again_under_its_version_starts_with_the_enabled_mods() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let tools = data.path().join("tools");
    import(&root, &data);
    fs::write(tools.join("SDL3.dll"), b"controller").unwrap();
    let maker = tools.join("maker-again");
    let mut started = None;
    for (files, bytes) in [
        ("v1/files", b"first"),
        (".next@v1/files/packed", b"again"),
        ("v1/files", b"third"),
    ] {
        if maker.try_exists().unwrap() {
            fs::remove_dir_all(&maker).unwrap();
        }
        let release = maker.join(files);
        fs::create_dir_all(release.join("bin")).unwrap();
        fs::write(release.join("bin/run.exe"), bytes).unwrap();
        let build = Installed {
            source: [4; 32].into(),
            sha256: [0; 32].into(),
            id: "again".into(),
            root: release,
            executable: "bin/run.exe".into(),
            version: "v1".into(),
            published: 1,
            fraction: String::new(),
            damaged: false,
            rules: crate::engine::list::Rules::default(),
            direct3d: None,
            engine: crate::engine::list::Engine::Larp,
        };
        for _ in 0..2 {
            let exe = prepare_build(&data, &build, &tools).unwrap();
            assert_eq!(fs::read(&exe).unwrap(), bytes);
            let view = exe.with_file_name("mods");
            assert_eq!(names(&view), ["cfg", "extra.asi"]);
            assert_eq!(fs::read(view.join("extra.asi")).unwrap(), b"code");
            assert_eq!(*started.get_or_insert_with(|| exe.clone()), exe);
        }
    }
    let folder = tools.join(".setup/makers").join("04".repeat(32));
    assert_eq!(names(&folder), ["v1"]);
}

/// A maker can put another file under the same version, so that the release at the same place loses
/// its `mods` folders or gains them: the start folder follows, and a person's own mod and a mod
/// turned on in the launcher stay.
#[test]
fn a_release_that_drops_or_adds_its_mods_folders_in_place_still_starts() {
    let release = |data: &DataFolder, has_mods: bool| {
        let root = data.path().join("tools/swapped");
        if root.try_exists().unwrap() {
            fs::remove_dir_all(&root).unwrap();
        }
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("bin/low.exe"), b"low").unwrap();
        if has_mods {
            for (folder, name) in [("mods", "top.dll"), ("bin/mods", "base.dll")] {
                fs::create_dir_all(root.join(folder)).unwrap();
                fs::write(root.join(folder).join(name), name).unwrap();
            }
        }
        Installed {
            source: [6; 32].into(),
            id: "swapped".into(),
            root,
            executable: "bin/low.exe".into(),
            ..bare(data)
        }
    };
    // What lies beside the executable without the release's own mods, and with them. A folder that
    // holds a mod of the person's alone is theirs and gets none of the release's.
    for (what, without, with) in [
        ("nothing", &[][..], &["base.dll"][..]),
        ("a person's own mod", &["mine.dll"], &["mine.dll"]),
        (
            "a mod turned on",
            &["cfg", "extra.asi"],
            &["base.dll", "cfg", "extra.asi", "top.dll"],
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        builds(&data);
        if what == "a mod turned on" {
            import(&root, &data);
        }
        let tools = data.path().join("tools");
        let start = |has_mods| {
            let build = release(&data, has_mods);
            let exe = prepare_build(&data, &build, &tools)
                .unwrap_or_else(|error| panic!("{what}, {has_mods}: {error}"));
            assert_eq!(fs::read(&exe).unwrap(), b"low", "{what}");
            exe.with_file_name("mods")
        };
        let listed = |folder: &Path| match fs::read_dir(folder) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            _ => names(folder),
        };
        let beside = start(true);
        let top = beside.ancestors().nth(2).unwrap().join("mods");
        let mine = beside.join("mine.dll");
        if what == "a person's own mod" {
            fs::write(&mine, b"mine").unwrap();
        }
        for (has_mods, expected, above) in [
            (false, without, &[][..]),
            (
                true,
                with,
                if what == "a mod turned on" {
                    &[][..]
                } else {
                    &["top.dll"][..]
                },
            ),
        ] {
            for _ in 0..2 {
                assert_eq!(start(has_mods), beside, "{what}");
                assert_eq!(listed(&beside), expected, "{what}, {has_mods}");
                assert_eq!(listed(&top), above, "{what}, {has_mods}");
            }
            if what == "a person's own mod" {
                assert_eq!(fs::read(&mine).unwrap(), b"mine");
            }
            if what == "a mod turned on" {
                assert_eq!(fs::read(beside.join("extra.asi")).unwrap(), b"code");
            }
        }
    }
}

/// The memory drive, which no folder for tests shares with the computer's disks.
fn other_drive(root: &Path) -> tempfile::TempDir {
    let folder = tempfile::tempdir_in("/dev/shm").unwrap();
    let device = |path: &Path| fs::metadata(path).unwrap().dev();
    assert_ne!(device(folder.path()), device(root), "two drives");
    folder
}

#[test]
fn a_linked_tools_folder_takes_mods_and_every_link_leads_to_its_place() {
    for flags in [RenameFlags::empty(), BOTH] {
        for on_another_drive in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let data = claim(&root);
            let drive = other_drive(&root);
            let far = if on_another_drive {
                drive.path().canonicalize().unwrap()
            } else {
                root.join("far")
            };
            fs::create_dir_all(&far).unwrap();
            let link = data.path().join("tools");
            symlink(&far, &link).unwrap();
            fault::deny(flags, Errno::INVAL);
            let builds = builds(&data);
            observe(&data, &builds, &Store::default(), false);
            let on = import(&root, &data);
            observe(&data, &builds, &on, true);
            let view = start_bare(&data);
            assert_eq!(loaded(&view), bundle());
            assert_eq!(fs::read_link(&view).unwrap(), data.path().join("game/mods"));
            for (name, target) in [("lone.exe", "bare/lone.exe"), ("SDL3.dll", "SDL3.dll")] {
                assert_eq!(
                    fs::read_link(view.with_file_name(name)).unwrap(),
                    far.join(target)
                );
            }
            let off = mods::set_enabled(&data, &on.installed()[0], false).unwrap();
            observe(&data, &builds, &off, false);
            assert_eq!(
                mods::set_enabled(&data, &off.installed()[0], true).unwrap(),
                on
            );
            observe(&data, &builds, &on, true);
            let empty = mods::remove(&data, &on.installed()[0]).unwrap();
            observe(&data, &builds, &empty, false);
            assert_eq!(names(&far.join(".mods")), [".established", "current"]);
            assert_eq!(fs::read_link(&link).unwrap(), far);
        }
    }
}

/// The links of a start folder led through the link at `tools` before its place was named.
#[test]
fn a_start_folder_whose_links_lead_through_the_link_is_made_anew() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let far = root.join("far");
    fs::create_dir_all(&far).unwrap();
    let link = data.path().join("tools");
    symlink(&far, &link).unwrap();
    let [flat, _] = builds(&data);
    let exe = start(&data, &flat);
    for (name, target) in [("flat.exe", "plane/flat.exe"), ("SDL3.dll", "SDL3.dll")] {
        let old = exe.with_file_name(name);
        fs::remove_file(&old).unwrap();
        symlink(link.join(target), &old).unwrap();
    }
    assert_eq!(start(&data, &flat), exe);
    assert_eq!(fs::read_link(&exe).unwrap(), far.join("plane/flat.exe"));
    assert_eq!(
        fs::read_link(exe.with_file_name("SDL3.dll")).unwrap(),
        far.join("SDL3.dll")
    );
}

#[test]
fn an_interrupted_change_behind_a_linked_tools_folder_recovers() {
    for (action, point, changed) in [
        ("import", Point::Linked, true),
        ("import", Point::Reserved, false),
        ("toggle", Point::Detached, false),
        ("toggle", Point::Linked, true),
        ("remove", Point::Detached, false),
        ("remove", Point::Linked, true),
        ("rollback", Point::Undo, false),
        ("rollback", Point::Payload, false),
        ("prepare", Point::Reserved, false),
    ] {
        // Shown when the test fails, whichever helper panics: the last line names the case.
        eprintln!("{action} at {}", point.name());
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let drive = other_drive(&root);
        let before = {
            let data = claim(&root);
            symlink(
                drive.path().canonicalize().unwrap(),
                data.path().join("tools"),
            )
            .unwrap();
            builds(&data);
            if action == "import" {
                Store::default()
            } else {
                import(&root, &data)
            }
        };
        interrupted(&root, action, point);
        let after = Store::read(&root.join("data")).unwrap();
        assert_eq!(after != before, changed, "{action} at {point:?}");
        let enabled = after
            .installed()
            .first()
            .is_some_and(mods::Installed::enabled);
        if point == Point::Undo {
            // The cut removal has deleted this file. Reading the records writes nothing, so the
            // file is back only once a start has put the kept copy in place.
            let data = claim(&root);
            let deleted = after.installed()[0].folder(&data).join("cfg/color");
            assert!(!deleted.try_exists().unwrap());
            let view = start(&data, &builds(&data)[1]).with_file_name("mods");
            let mut files = vec![("base.dll".to_owned(), b"base".to_vec())];
            files.extend(bundle());
            assert_eq!(loaded(&view), files);
            assert_eq!(fs::read(&deleted).unwrap(), b"cyan");
        }
        for _ in 0..2 {
            let data = claim(&root);
            observe(&data, &builds(&data), &after, enabled);
        }
        let data = claim(&root);
        if let Some(item) = after.installed().first() {
            assert_eq!(mods::remove(&data, item).unwrap(), Store::default());
        }
        let on = import(&root, &data);
        observe(&data, &builds(&data), &on, true);
    }
}

#[test]
fn a_link_moved_between_two_operations_lets_the_store_at_its_new_place_alone_count() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let [first, second] = ["first", "second"].map(|name| root.join(name));
    for folder in [&first, &second] {
        fs::create_dir_all(folder).unwrap();
    }
    let link = data.path().join("tools");
    let lead_to = |place: &Path| {
        if link.is_symlink() {
            fs::remove_file(&link).unwrap();
        }
        symlink(place, &link).unwrap();
    };
    lead_to(&first);
    let on = import(&root, &data);
    observe(&data, &builds(&data), &on, true);
    let kept = super::snapshot(&first);
    lead_to(&second);
    observe(&data, &builds(&data), &Store::default(), false);
    assert!(matches!(
        mods::set_enabled(&data, &on.installed()[0], false),
        Err(mods::Error::Changed)
    ));
    let other = import(&root, &data);
    observe(&data, &builds(&data), &other, true);
    assert_eq!(super::snapshot(&first), kept);
    let kept = super::snapshot(&second);
    lead_to(&first);
    let off = mods::set_enabled(&data, &on.installed()[0], false).unwrap();
    observe(&data, &builds(&data), &off, false);
    assert_eq!(super::snapshot(&second), kept);
}

/// What the person made of the files is what a removal copies and what its undoing brings back.
#[test]
fn an_interrupted_removal_of_an_edited_mod_brings_back_the_edits() {
    for (action, point) in [
        ("remove", Point::Noted),
        ("remove", Point::Detached),
        ("rollback", Point::Undo),
        ("rollback", Point::Payload),
        ("rollback", Point::Restored),
        ("removed", Point::Undo),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let before = import(&root, &claim(&root));
        fs::remove_dir_all(root.join("bundle")).unwrap();
        let package = root
            .join("data/tools/.mods")
            .join(before.installed()[0].slot());
        fs::write(package.join("extra.asi"), b"").unwrap();
        fs::write(package.join("cfg/color"), b"magenta").unwrap();
        interrupted(&root, action, point);
        for _ in 0..2 {
            let data = claim(&root);
            assert_eq!(
                loaded(&start_bare(&data)),
                [
                    ("cfg/color".to_owned(), b"magenta".to_vec()),
                    ("extra.asi".to_owned(), Vec::new()),
                ],
                "{action} at {point:?}"
            );
            assert_eq!(Store::read(data.path()).unwrap(), before);
        }
        let data = claim(&root);
        assert_eq!(
            mods::remove(&data, &before.installed()[0]).unwrap(),
            Store::default()
        );
        assert!(!package.try_exists().unwrap());
        assert_eq!(loaded(&start_bare(&data)), []);
    }
}

#[test]
fn an_error_at_any_step_leaves_one_generation_and_the_next_change_works() {
    let steps = [
        Point::Noted,
        Point::Pending,
        Point::Detached,
        Point::Reserved,
        Point::Linked,
        Point::Committed,
    ];
    for flags in [BOTH, RenameFlags::EXCHANGE] {
        for point in steps {
            if point == Point::Reserved && flags != BOTH {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let data = claim(&root);
            let builds = builds(&data);
            let on = import(&root, &data);
            observe(&data, &builds, &on, true);
            fault::deny(flags, Errno::INVAL);
            fault::fail_at(point);
            assert!(matches!(
                mods::set_enabled(&data, &on.installed()[0], false),
                Err(mods::Error::File(e)) if Errno::from_io_error(&e) == Some(Errno::IO)
            ));
            assert_eq!(fault::unreached(), None, "{point:?}");
            if matches!(point, Point::Detached | Point::Reserved) {
                mods::active(&Tools::find(data.path()).unwrap()).unwrap_err();
            }
            let after = Store::read(data.path()).unwrap();
            let enabled = !matches!(point, Point::Linked | Point::Committed);
            assert_eq!(after.installed()[0].enabled(), enabled, "{point:?}");
            assert_eq!(after == on, enabled);
            for _ in 0..2 {
                observe(&data, &builds, &after, enabled);
            }
            let next = mods::set_enabled(&data, &after.installed()[0], !enabled).unwrap();
            observe(&data, &builds, &next, !enabled);
        }
    }
}

#[test]
fn an_error_during_a_removal_keeps_the_whole_mod_installed() {
    for point in [Point::Noted, Point::Undo, Point::Payload, Point::Restored] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let builds = builds(&data);
        let before = import(&root, &data);
        observe(&data, &builds, &before, true);
        fs::remove_dir_all(root.join("bundle")).unwrap();
        fault::reset();
        if point != Point::Noted {
            fault::fail_cleanup();
        }
        fault::fail_at(point);
        assert!(matches!(
            mods::remove(&data, &before.installed()[0]),
            Err(mods::Error::File(e)) if Errno::from_io_error(&e) == Some(Errno::IO)
        ));
        assert_eq!(fault::unreached(), None, "{point:?}");
        assert_eq!(Store::read(data.path()).unwrap(), before);
        for _ in 0..2 {
            observe(&data, &builds, &before, true);
        }
        assert_eq!(
            mods::remove(&data, &before.installed()[0]).unwrap(),
            Store::default()
        );
        observe(&data, &builds, &Store::default(), false);
    }
}

#[test]
fn a_replaced_staging_folder_is_not_switched_in() {
    for when in [fault::Replace::BeforeCheck, fault::Replace::BeforeRename] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let builds = builds(&data);
        let on = import(&root, &data);
        observe(&data, &builds, &on, true);
        fault::reset();
        fault::replace_at(when);
        assert!(matches!(
            mods::set_enabled(&data, &on.installed()[0], false),
            Err(mods::Error::Changed)
        ));
        assert_eq!(Store::read(data.path()).unwrap(), on);
        for _ in 0..2 {
            observe(&data, &builds, &on, true);
        }
        let off = mods::set_enabled(&data, &on.installed()[0], false).unwrap();
        observe(&data, &builds, &off, false);
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let prepared = builds(&data);
    fault::reset();
    fault::replace_at(fault::Replace::BeforeCheck);
    assert!(matches!(
        prepare_build(&data, &prepared[0], &data.path().join("tools")),
        Err(SetupError::Mods(mods::Error::Changed))
    ));
    for build in &prepared {
        start(&data, build);
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let prepared = builds(&data);
    let source = root.join("bundle");
    fs::create_dir_all(source.join("cfg")).unwrap();
    fs::write(source.join("extra.asi"), b"code").unwrap();
    fs::write(source.join("cfg/color"), b"cyan").unwrap();
    fault::reset();
    fault::replace_at(fault::Replace::BeforeRename);
    assert!(matches!(
        mods::inspect(&source)
            .unwrap()
            .import(&data, &Cancel::default()),
        Err(mods::Error::Changed)
    ));
    assert_eq!(Store::read(data.path()).unwrap(), Store::default());
    let on = mods::inspect(&source)
        .unwrap()
        .import(&data, &Cancel::default())
        .unwrap();
    observe(&data, &prepared, &on, true);

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let prepared = builds(&data);
    fault::reset();
    fault::replace_at(fault::Replace::BeforeRename);
    assert!(matches!(
        prepare_build(&data, &prepared[0], &data.path().join("tools")),
        Err(SetupError::Mods(mods::Error::Changed))
    ));
    for build in &prepared {
        start(&data, build);
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let prepared = builds(&data);
    let on = import(&root, &data);
    observe(&data, &prepared, &on, true);
    let off = mods::set_enabled(&data, &on.installed()[0], false).unwrap();
    fault::reset();
    fault::replace_at(fault::Replace::BeforeRename);
    assert!(matches!(
        prepare_build(&data, &prepared[0], &data.path().join("tools")),
        Err(SetupError::Mods(mods::Error::Changed))
    ));
    observe(&data, &prepared, &off, false);
}

fn inode(path: &Path) -> u64 {
    fs::symlink_metadata(path).unwrap().ino()
}

fn only(folder: &Path, prefix: &str) -> String {
    let mut names = names(folder);
    names.retain(|name| name.starts_with(prefix));
    assert_eq!(names.len(), 1, "{prefix}: {names:?}");
    names.remove(0)
}

/// The next start of the computer can give the drive another device number, and no test can
/// restart it. A record without one cannot depend on it.
#[test]
fn the_recovery_records_hold_inode_numbers_and_no_device_number() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let store = root.join("data/tools/.mods");
    let lock = root.join("data/game.lock");
    let before = import(&root, &claim(&root));
    let read = |marker: &Path| -> serde_json::Value {
        serde_json::from_slice(&fs::read(marker).unwrap()).unwrap()
    };
    interrupted(&root, "toggle", Point::Detached);
    let marker = store.join(".current.pending");
    let saved = only(&store, ".prior-");
    assert_eq!(
        read(&marker),
        serde_json::json!([inode(&marker), {
            "parent": inode(&store), "lock": inode(&lock), "name": "current",
            "before": inode(&store.join(&saved)),
            "after": inode(&store.join(only(&store, "view-"))),
            "saved": saved,
        }])
    );
    let data = claim(&root);
    observe(&data, &builds(&data), &before, true);
    drop(data);
    fs::remove_dir_all(store.join(only(&store, "view-"))).unwrap();
    interrupted_without(&root, RenameFlags::empty(), "rollback", Point::Undo);
    let marker = store.join(".removing");
    let (view, backup) = (only(&store, "view-"), only(&store, "removed-"));
    let slot = before.installed()[0].slot();
    assert_eq!(
        read(&marker),
        serde_json::json!([inode(&marker), {
            "root": inode(&store), "lock": inode(&lock),
            "current": inode(&store.join("current")),
            "previous": inode(&store.join(&view)), "view": view,
            "original": inode(&store.join(slot)), "slot": slot,
            "copy": inode(&store.join(&backup)), "backup": backup,
            // Of `{"cfg/color":[4,"<sha256 of cyan>"],"extra.asi":[4,"<sha256 of code>"]}`.
            "payload": "af3dcc69144520fd883c4db3f906d1933d7b7587b4836dc2be6000502cb796d2",
        }])
    );
}

#[test]
fn an_io_error_is_not_a_missing_rename_flag() {
    for error in [Errno::IO, Errno::NOSPC, Errno::ACCESS] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let builds = builds(&data);
        fault::deny(BOTH, error);
        prepare_build(&data, &builds[0], &data.path().join("tools")).unwrap_err();
        assert_eq!(fault::hits(), RenameFlags::NOREPLACE);
        fault::reset();
        let store = import(&root, &data);
        observe(&data, &builds, &store, true);
        fault::deny(BOTH, error);
        assert!(matches!(
            mods::set_enabled(&data, &store.installed()[0], false),
            Err(mods::Error::File(e)) if Errno::from_io_error(&e) == Some(error)
        ));
        assert_eq!(fault::hits(), RenameFlags::EXCHANGE);
        fault::reset();
        observe(&data, &builds, &store, true);
        let off = mods::set_enabled(&data, &store.installed()[0], false).unwrap();
        observe(&data, &builds, &off, false);
    }
}

fn interrupted(root: &Path, action: &str, point: Point) {
    interrupted_without(root, BOTH, action, point);
}

fn interrupted_without(root: &Path, flags: RenameFlags, action: &str, point: Point) {
    let status = Command::new(env::current_exe().unwrap())
        .args([
            "engine::setup::tests::recovery::interrupted_change",
            "--exact",
            "--ignored",
        ])
        .env("CHANGE_ROOT", root)
        .env("CHANGE_FLAGS", flags.bits().to_string())
        .env("CHANGE_ACTION", action)
        .env("CHANGE_POINT", point.name())
        .status()
        .unwrap();
    assert_eq!(
        status.code(),
        Some(73),
        "{action} at {point:?} without {flags:?}"
    );
}

#[test]
#[ignore = "started by the publication interruption tests"]
fn interrupted_change() {
    let root = PathBuf::from(env::var_os("CHANGE_ROOT").unwrap());
    let data = claim(&root);
    let flags = env::var("CHANGE_FLAGS").unwrap().parse().unwrap();
    fault::deny(RenameFlags::from_bits(flags).unwrap(), Errno::NOSYS);
    fault::stop_at(env::var("CHANGE_POINT").unwrap());
    let builds = builds(&data);
    match env::var("CHANGE_ACTION").unwrap().as_str() {
        "bare" => {
            start_bare(&data);
        }
        "above" => {
            start_above(&data);
        }
        "import" => {
            import(&root, &data);
        }
        "toggle" => {
            let store = Store::read(data.path()).unwrap();
            mods::set_enabled(&data, &store.installed()[0], false).unwrap();
        }
        action @ ("remove" | "rollback" | "removed") => {
            let store = Store::read(data.path()).unwrap();
            if action == "rollback" {
                fault::fail_cleanup();
            } else if action == "removed" {
                fault::fail_removed();
            }
            mods::remove(&data, &store.installed()[0]).unwrap();
        }
        "prepare" => {
            start(&data, &builds[0]);
        }
        "replace" => {
            prepare_build(&data, &builds[1], &root.join("new")).unwrap();
        }
        _ => panic!("unknown operation"),
    }
    panic!("the publication point was not reached");
}

#[test]
fn two_reopens_after_a_kill_select_one_complete_generation() {
    let points = [
        Point::Noted,
        Point::Pending,
        Point::Detached,
        Point::Reserved,
        Point::Linked,
        Point::Committed,
    ];
    // The first creation takes one step where the drive lacks the exchange alone.
    for (flags, actions) in [
        (
            BOTH,
            &["import", "toggle", "remove", "prepare", "replace", "first"][..],
        ),
        (
            RenameFlags::EXCHANGE,
            &["toggle", "remove", "prepare", "replace"],
        ),
    ] {
        for (&action, point) in actions
            .iter()
            .flat_map(|action| points.map(|point| (action, point)))
        {
            if matches!(action, "import" | "first") && point == Point::Detached
                || flags != BOTH && point == Point::Reserved
                || action == "prepare" && point == Point::Reserved
            {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let before = {
                let data = claim(&root);
                let builds = builds(&data);
                if action != "first" {
                    observe(&data, &builds, &Store::default(), false);
                }
                if action == "replace" {
                    fs::create_dir_all(root.join("new")).unwrap();
                    fs::write(root.join("new/SDL3.dll"), b"new").unwrap();
                }
                if matches!(action, "import" | "first") {
                    Store::default()
                } else {
                    import(&root, &data)
                }
            };
            let child = if action == "first" { "prepare" } else { action };
            interrupted_without(&root, flags, child, point);
            if point == Point::Detached {
                assert_eq!(Store::read(&root.join("data")).unwrap(), before);
                let retry = if action == "replace" {
                    child
                } else {
                    "prepare"
                };
                interrupted_without(&root, flags, retry, Point::Recovered);
            }
            let after = Store::read(&root.join("data")).unwrap();
            let changed = matches!(point, Point::Linked | Point::Committed);
            match action {
                "import" if changed => {
                    let [item] = after.installed() else {
                        panic!("one package")
                    };
                    assert_eq!(
                        (item.name(), item.enabled(), item.is_local()),
                        ("bundle", true, true)
                    );
                }
                "toggle" if changed => {
                    let [item] = after.installed() else {
                        panic!("the disabled package is still installed")
                    };
                    assert_eq!(item.slot(), before.installed()[0].slot());
                    assert!(!item.enabled());
                }
                "remove" if changed => assert_eq!(after, Store::default()),
                _ => assert_eq!(after, before),
            }
            for _ in 0..2 {
                let data = claim(&root);
                observe(
                    &data,
                    &builds(&data),
                    &after,
                    after
                        .installed()
                        .first()
                        .is_some_and(mods::Installed::enabled),
                );
            }
            let data = claim(&root);
            if let Some(item) = after.installed().first() {
                assert_eq!(mods::remove(&data, item).unwrap(), Store::default());
            }
            let on = import(&root, &data);
            observe(&data, &builds(&data), &on, true);
        }
    }
}

#[test]
fn a_new_occupant_blocks_recovery_and_survives_both_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let before = import(&root, &claim(&root));
    interrupted(&root, "toggle", Point::Detached);
    let data = claim(&root);
    let current = data.path().join("tools/.mods/current");
    let other = root.join("other");
    fs::write(&other, b"keep").unwrap();
    symlink(&other, &current).unwrap();
    let builds = builds(&data);
    for _ in 0..2 {
        Store::read(data.path()).unwrap_err();
        prepare_build(&data, &builds[0], &data.path().join("tools")).unwrap_err();
        assert_eq!(fs::read_link(&current).unwrap(), other);
        assert_eq!(fs::read(&other).unwrap(), b"keep");
        assert_eq!(
            fs::read(before.installed()[0].folder(&data).join("extra.asi")).unwrap(),
            b"code"
        );
    }
    fs::remove_file(&current).unwrap();
    // An empty folder holds no bytes to lose, and still nothing proves whose it is.
    fs::create_dir_all(&current).unwrap();
    let newcomer = inode(&current);
    for _ in 0..2 {
        Store::read(data.path()).unwrap_err();
        prepare_build(&data, &builds[0], &data.path().join("tools")).unwrap_err();
        mods::set_enabled(&data, &before.installed()[0], false).unwrap_err();
        assert_eq!(inode(&current), newcomer);
    }
    fs::remove_dir(&current).unwrap();
    observe(&data, &builds, &before, true);
    drop(data);
    interrupted(&root, "toggle", Point::Reserved);
    let data = claim(&root);
    fs::write(current.join("keep"), b"unrelated").unwrap();
    for _ in 0..2 {
        Store::read(data.path()).unwrap_err();
        prepare_build(&data, &builds[0], &data.path().join("tools")).unwrap_err();
        assert_eq!(fs::read(current.join("keep")).unwrap(), b"unrelated");
    }
    fs::remove_file(current.join("keep")).unwrap();
    observe(&data, &builds, &before, true);
}

#[test]
fn a_lost_current_is_not_an_empty_installation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = claim(&root);
    let before = import(&root, &data);
    let builds = builds(&data);
    let current = data.path().join("tools/.mods/current");
    let saved = root.join("prior");
    fs::rename(&current, &saved).unwrap();
    for _ in 0..2 {
        Store::read(data.path()).unwrap_err();
        prepare_build(&data, &builds[0], &data.path().join("tools")).unwrap_err();
        mods::remove(&data, &before.installed()[0]).unwrap_err();
        assert!(!current.try_exists().unwrap());
    }
    fs::rename(saved, current).unwrap();
    observe(&data, &builds, &before, true);
}

#[test]
fn a_failed_unlink_restores_the_complete_package_without_flags() {
    for flags in MODES {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let before = import(&root, &data);
        let builds = builds(&data);
        observe(&data, &builds, &before, true);
        fs::remove_dir_all(root.join("bundle")).unwrap();
        fault::deny(flags, Errno::INVAL);
        fault::fail_cleanup();
        assert!(matches!(
            mods::remove(&data, &before.installed()[0]),
            Err(mods::Error::File(e)) if e.kind() == std::io::ErrorKind::StorageFull
        ));
        // The removal, the package put back, the loading view put back.
        let swap: &[_] = if flags.contains(RenameFlags::EXCHANGE) {
            &[RenameFlags::EXCHANGE, RenameFlags::NOREPLACE]
        } else {
            &[RenameFlags::EXCHANGE]
        };
        assert_eq!(fault::attempts(), swap.repeat(3));
        assert_eq!(fault::hits(), refused_by_a_swap(flags));
        for _ in 0..2 {
            observe(&data, &builds, &before, true);
        }
        assert_eq!(
            mods::remove(&data, &before.installed()[0]).unwrap(),
            Store::default()
        );
    }
}

#[test]
fn a_kill_during_rollback_keeps_the_previous_payload_recoverable() {
    for (flags, action, point) in MODES
        .into_iter()
        .flat_map(|flags| {
            [Point::Undo, Point::Payload, Point::Restored].map(|point| (flags, "rollback", point))
        })
        .chain([(RenameFlags::empty(), "remove", Point::Noted)])
    {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let before = {
            let data = claim(&root);
            let before = import(&root, &data);
            observe(&data, &builds(&data), &before, true);
            fs::remove_dir_all(root.join("bundle")).unwrap();
            before
        };
        interrupted_without(&root, flags, action, point);
        for _ in 0..2 {
            let data = claim(&root);
            let builds = builds(&data);
            start(&data, &builds[1]);
            observe(&data, &builds, &before, true);
        }
        let data = claim(&root);
        assert_eq!(
            mods::remove(&data, &before.installed()[0]).unwrap(),
            Store::default()
        );
    }
}

#[test]
fn every_rollback_switch_survives_a_second_interruption() {
    for (action, boundary) in [
        ("rollback", Point::Undo),
        ("removed", Point::Undo),
        ("rollback", Point::Payload),
    ] {
        for point in [
            Point::Noted,
            Point::Pending,
            Point::Detached,
            Point::Reserved,
            Point::Linked,
            Point::Committed,
        ] {
            if action == "removed" && point == Point::Detached {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let before = import(&root, &claim(&root));
            fs::remove_dir_all(root.join("bundle")).unwrap();
            interrupted(&root, action, boundary);
            interrupted(&root, "prepare", point);
            if point == Point::Detached {
                interrupted(&root, "prepare", Point::Recovered);
            }
            for _ in 0..2 {
                let data = claim(&root);
                let builds = builds(&data);
                start(&data, &builds[0]);
                observe(&data, &builds, &before, true);
            }
            let data = claim(&root);
            let off = mods::set_enabled(&data, &before.installed()[0], false).unwrap();
            observe(&data, &builds(&data), &off, false);
        }
    }
}

#[test]
fn changed_recovery_evidence_or_lock_cannot_authorize_a_launch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let before = import(&root, &claim(&root));
    interrupted(&root, "toggle", Point::Detached);
    let data = claim(&root);
    let builds = builds(&data);
    let store = data.path().join("tools/.mods");
    let marker = store.join(".current.pending");
    let lock = data.path().join("game.lock");
    let saved = root.join("saved");
    for path in [&marker, &lock] {
        fs::rename(path, &saved).unwrap();
        fs::write(path, fs::read(&saved).unwrap()).unwrap();
        for _ in 0..2 {
            prepare_build(&data, &builds[0], &data.path().join("tools")).unwrap_err();
            mods::set_enabled(&data, &before.installed()[0], false).unwrap_err();
            assert_eq!(fs::read(path).unwrap(), fs::read(&saved).unwrap());
            assert!(!store.join("current").try_exists().unwrap());
            assert_eq!(
                fs::read(before.installed()[0].folder(&data).join("cfg/color")).unwrap(),
                b"cyan"
            );
        }
        fs::remove_file(path).unwrap();
        fs::rename(&saved, path).unwrap();
    }
    observe(&data, &builds, &before, true);
}

#[test]
fn an_occupant_at_publication_cannot_be_replaced_or_swept() {
    for flags in MODES {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = claim(&root);
        let builds = builds(&data);
        fault::deny(flags, Errno::INVAL);
        fault::occupy();
        prepare_build(&data, &builds[0], &data.path().join("tools")).unwrap_err();
        let makers = data.path().join("tools/.setup/makers");
        let ready = makers.join("01".repeat(32)).join("v1");
        assert_eq!(fs::read(ready.join("keep")).unwrap(), b"unrelated");
        prepare_build(&data, &builds[0], &data.path().join("tools")).unwrap_err();
        assert_eq!(fs::read(ready.join("keep")).unwrap(), b"unrelated");
        fs::rename(ready, root.join("saved")).unwrap();
        start(&data, &builds[0]);
        fault::occupy();
        let source = root.join("local.dll");
        fs::write(&source, b"local").unwrap();
        mods::inspect(&source)
            .unwrap()
            .import(&data, &Cancel::default())
            .unwrap_err();
        let current = data.path().join("tools/.mods/current");
        assert_eq!(fs::read(current.join("keep")).unwrap(), b"unrelated");
        Store::read(data.path()).unwrap_err();
        fs::rename(current, root.join("newcomer")).unwrap();
        let on = import(&root, &data);
        observe(&data, &builds, &on, true);
    }
}
