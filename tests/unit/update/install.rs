//! "Which installation this is": every row of the table in `self-update.md`.

use std::fs;
use std::path::Path;

#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};

use crate::engine::update::install::{
    Facts, Installation, PackageManager, Running, Unclear, answer, manager_for,
};

use super::*;

fn replaceable_facts() -> Facts {
    Facts {
        names_running: true,
        links: 1,
        owner_self: true,
        folder_writable: true,
        bundle: false,
    }
}

fn package(path: &Path, manager: Option<PackageManager>) -> Installation {
    Installation::Package {
        path: path.to_owned(),
        manager,
    }
}

fn unclear(path: &Path, reason: Unclear) -> Installation {
    Installation::Unclear {
        path: path.to_owned(),
        reason,
    }
}

/// A file of the test's own, executable on Unix, in a folder of its own.
fn stand_in(scratch: &Scratch, folder: &str, name: &str) -> PathBuf {
    let app = scratch.path().join(folder);
    fs::create_dir_all(&app).unwrap();
    let path = app.join(name);
    fs::write(&path, b"stand-in").unwrap();
    #[cfg(unix)]
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn the_table_answers_each_row_as_it_says() {
    let home = Path::new("/home/person/Applications/Sixstar.AppImage");
    assert_eq!(
        answer(home, &replaceable_facts(), &|_| false),
        Installation::Replaceable {
            path: home.to_owned()
        }
    );

    // Package locations, with what the system is pretended to have.
    #[cfg(unix)]
    {
        let none = |_: &str| false;
        let usr = Path::new("/usr/bin/sixstar");
        for (program, manager) in [
            ("pacman", PackageManager::Pacman),
            ("apt", PackageManager::Apt),
            ("dnf", PackageManager::Dnf),
            ("zypper", PackageManager::Zypper),
        ] {
            let has = move |name: &str| name == program;
            assert_eq!(
                answer(usr, &replaceable_facts(), &has),
                package(usr, Some(manager)),
                "{program}"
            );
        }
        assert_eq!(answer(usr, &replaceable_facts(), &none), package(usr, None));
        let opt = Path::new("/opt/Sixstar/sixstar");
        assert_eq!(
            answer(opt, &replaceable_facts(), &|name| name == "apt"),
            package(opt, Some(PackageManager::Apt))
        );
        for (path, manager) in [
            ("/nix/store/abc-sixstar/bin/sixstar", PackageManager::Nix),
            ("/snap/sixstar/1/sixstar", PackageManager::Snap),
            ("/app/bin/sixstar", PackageManager::Flatpak),
        ] {
            let path = Path::new(path);
            assert_eq!(
                answer(path, &replaceable_facts(), &none),
                package(path, Some(manager)),
                "{path:?}"
            );
        }
        let gnu = Path::new("/gnu/store/abc-sixstar/bin/sixstar");
        assert_eq!(
            answer(gnu, &replaceable_facts(), &|_| true),
            package(gnu, None)
        );
    }
    #[cfg(windows)]
    {
        let program_files = Path::new(r"C:\Program Files\SixStar\sixstar.exe");
        assert_eq!(
            answer(program_files, &replaceable_facts(), &|_| true),
            package(program_files, None)
        );
        let x86 = Path::new(r"C:\Program Files (x86)\SixStar\sixstar.exe");
        assert_eq!(
            answer(x86, &replaceable_facts(), &|_| true),
            package(x86, None)
        );
    }

    // A build folder holds cargo's CACHEDIR.TAG in the folder above debug or release.
    let scratch = Scratch::new("install-build");
    let target = scratch.path().join("project/target");
    fs::create_dir_all(target.join("debug")).unwrap();
    fs::create_dir_all(target.join("release")).unwrap();
    fs::write(target.join("CACHEDIR.TAG"), b"Signature: cargo").unwrap();
    for profile in ["debug", "release"] {
        let path = target.join(profile).join("sixstar");
        fs::write(&path, b"stand-in").unwrap();
        let path = std::path::absolute(&path).unwrap();
        let running = Running::at(&path).unwrap();
        assert_eq!(
            running.installation(),
            Installation::Development { path },
            "{profile}"
        );
    }
    let loose = scratch.path().join("project/target/debug/deeper/sixstar");
    fs::create_dir_all(loose.parent().unwrap()).unwrap();
    fs::write(&loose, b"stand-in").unwrap();
    let loose = std::path::absolute(&loose).unwrap();
    assert_eq!(
        Running::at(&loose).unwrap().installation(),
        Installation::Replaceable { path: loose }
    );
    let no_tag = scratch.path().join("other/build/debug/sixstar");
    fs::create_dir_all(no_tag.parent().unwrap()).unwrap();
    fs::write(&no_tag, b"stand-in").unwrap();
    let no_tag = std::path::absolute(&no_tag).unwrap();
    assert_eq!(
        Running::at(&no_tag).unwrap().installation(),
        Installation::Replaceable { path: no_tag }
    );

    // The unclear rows after the path itself.
    let mut facts = replaceable_facts();
    facts.names_running = false;
    assert_eq!(
        answer(home, &facts, &|_| false),
        unclear(home, Unclear::PathChanged)
    );
    let mut facts = replaceable_facts();
    facts.links = 2;
    assert_eq!(
        answer(home, &facts, &|_| false),
        unclear(home, Unclear::Linked)
    );
    let mut facts = replaceable_facts();
    facts.bundle = true;
    assert_eq!(
        answer(home, &facts, &|_| false),
        unclear(home, Unclear::Bundle)
    );
    let mut facts = replaceable_facts();
    facts.owner_self = false;
    assert_eq!(answer(home, &facts, &|_| false), package(home, None));
    let mut facts = replaceable_facts();
    facts.folder_writable = false;
    assert_eq!(
        answer(home, &facts, &|_| false),
        unclear(home, Unclear::NotWritable)
    );
}

#[test]
fn managers_are_named_by_where_the_file_lies_and_what_the_system_has() {
    #[cfg(unix)]
    {
        let usr = Path::new("/usr/bin/sixstar");
        assert_eq!(
            manager_for(usr, &|name| name == "pacman"),
            Some(PackageManager::Pacman)
        );
        assert_eq!(
            manager_for(usr, &|name| name == "apt"),
            Some(PackageManager::Apt)
        );
        assert_eq!(
            manager_for(usr, &|name| name == "dnf"),
            Some(PackageManager::Dnf)
        );
        assert_eq!(
            manager_for(usr, &|name| name == "zypper"),
            Some(PackageManager::Zypper)
        );
        assert_eq!(
            manager_for(usr, &|name| name == "pacman" || name == "apt"),
            Some(PackageManager::Pacman)
        );
        assert_eq!(manager_for(usr, &|_| false), None);
        assert_eq!(
            manager_for(Path::new("/nix/store/x/bin/sixstar"), &|_| false),
            Some(PackageManager::Nix)
        );
        assert_eq!(
            manager_for(Path::new("/nix/store/x/bin/sixstar"), &|_| true),
            Some(PackageManager::Nix)
        );
        assert_eq!(
            manager_for(Path::new("/snap/sixstar/1/sixstar"), &|_| false),
            Some(PackageManager::Snap)
        );
        assert_eq!(
            manager_for(Path::new("/app/bin/sixstar"), &|_| false),
            Some(PackageManager::Flatpak)
        );
        assert_eq!(
            manager_for(Path::new("/gnu/store/x/bin/sixstar"), &|_| true),
            None
        );
        assert_eq!(
            manager_for(Path::new("/home/person/sixstar"), &|_| true),
            None
        );
    }
    #[cfg(not(unix))]
    {
        let program_files = Path::new(r"C:\Program Files\SixStar\sixstar.exe");
        assert_eq!(manager_for(program_files, &|_| true), None);
    }
    for manager in [
        PackageManager::Pacman,
        PackageManager::Apt,
        PackageManager::Dnf,
        PackageManager::Zypper,
        PackageManager::Nix,
        PackageManager::Flatpak,
        PackageManager::Snap,
    ] {
        assert_eq!(
            manager.name(),
            match manager {
                PackageManager::Pacman => "pacman",
                PackageManager::Apt => "apt",
                PackageManager::Dnf => "dnf",
                PackageManager::Zypper => "zypper",
                PackageManager::Nix => "nix",
                PackageManager::Flatpak => "flatpak",
                PackageManager::Snap => "snap",
            }
        );
    }
}

#[test]
fn a_running_file_the_system_lost_or_another_one_took_is_unclear() {
    let scratch = Scratch::new("install-lost");

    // A plain file the person owns in a writable folder is replaceable at its path.
    let path = stand_in(&scratch, "plain", "sixstar.AppImage");
    let running = Running::at(&path).unwrap();
    assert_eq!(
        running.installation(),
        Installation::Replaceable { path: path.clone() }
    );

    // A second hard link makes it unclear; taking that link away makes it replaceable again.
    let other = scratch.path().join("linked");
    fs::hard_link(&path, &other).unwrap();
    assert_eq!(running.installation(), unclear(&path, Unclear::Linked));
    fs::remove_file(&other).unwrap();
    assert_eq!(
        running.installation(),
        Installation::Replaceable { path: path.clone() }
    );

    // Another program replacing the file at the path.
    let moved = scratch.path().join("moved");
    fs::rename(&path, &moved).unwrap();
    assert_eq!(running.installation(), unclear(&path, Unclear::PathChanged));
    fs::write(&path, b"another program").unwrap();
    assert_eq!(running.installation(), unclear(&path, Unclear::PathChanged));
    fs::remove_file(&path).unwrap();
    assert_eq!(running.installation(), unclear(&path, Unclear::PathChanged));

    // A moved running file that is still there under its new name.
    let was = moved.clone();
    let moved = Running::at(&moved).unwrap();
    let renamed = scratch.path().join("renamed");
    fs::rename(moved.path(), &renamed).unwrap();
    assert_eq!(moved.installation(), unclear(&was, Unclear::PathChanged));

    // A link at the path is never a place to replace: the file a link leads to is the running
    // file, not the link.
    #[cfg(unix)]
    {
        let real = stand_in(&scratch, "linked-to", "real");
        let link = scratch.path().join("linked-to/run");
        symlink(&real, &link).unwrap();
        let through_link = Running::at(&link).unwrap();
        assert_eq!(
            through_link.installation(),
            unclear(&link, Unclear::PathChanged)
        );
    }
}

#[cfg(unix)]
#[test]
fn a_folder_the_person_may_not_write_is_unclear() {
    let scratch = Scratch::new("install-readonly");
    let path = stand_in(&scratch, "locked", "sixstar");
    let folder = path.parent().unwrap().to_owned();
    let running = Running::at(&path).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    let installation = running.installation();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(installation, unclear(&path, Unclear::NotWritable));
}

#[cfg(target_os = "macos")]
#[test]
fn a_file_inside_an_app_bundle_is_unclear() {
    let scratch = Scratch::new("install-bundle");
    let path = scratch
        .path()
        .join("Applications/Sixstar.app/Contents/MacOS/sixstar");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"stand-in").unwrap();
    let path = std::path::absolute(&path).unwrap();
    assert_eq!(
        Running::at(&path).unwrap().installation(),
        unclear(&path, Unclear::Bundle)
    );
}

#[test]
fn the_running_file_asks_the_system_and_names_its_own_path() {
    let running = Running::current().expect("the test program's own file");
    assert!(running.path().is_absolute(), "{:?}", running.path());
    assert_eq!(running.installation().path(), running.path());
    Running::at(&scratch_missing()).unwrap_err();
}

fn scratch_missing() -> PathBuf {
    let scratch = Scratch::new("install-missing");
    scratch.path().join("there-is-no-file")
}
