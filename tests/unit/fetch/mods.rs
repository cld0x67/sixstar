use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use aws_lc_rs::digest;
use tar::EntryType;

use super::archives::{file, folder, link, second_name, tar, tar_gz, zip};
use super::server::{self, Server};
use super::{Cancel, FetchError, Scratch, fs, quick};
use crate::engine::list::{self, Kind, Mod, ModFile};
use crate::engine::mods::{self, Error, Store};
use crate::engine::state::{DataFolder, Folders, State};

fn data(root: &Scratch) -> DataFolder {
    let mut state = State::open(Folders {
        config: root.join("config"),
        data: root.join("data"),
    })
    .unwrap();
    state.settings_mut().game_folder = Some(root.join("originals"));
    state.settings_mut().game_exe = Some(root.join("originals/start.exe"));
    state.judge().unwrap()
}

fn package(server: &Server, bytes: &[u8], kind: Kind, names: &[&str]) -> Mod {
    Mod {
        id: "light".to_owned(),
        name: "Light".to_owned(),
        line: "Light kit".to_owned(),
        credits: "Samples".to_owned(),
        licence: "MIT".to_owned(),
        group: None,
        maker: None,
        tested: false,
        needs: vec![],
        files: vec![ModFile {
            file: list::File {
                addresses: vec![server.address("release")],
                kind,
                size: bytes.len() as u64,
                sha256: digest::digest(&digest::SHA256, bytes)
                    .as_ref()
                    .try_into()
                    .unwrap(),
            },
            installed: names.iter().map(|name| (*name).to_owned()).collect(),
            within: None,
        }],
    }
}

fn install(data: &DataFolder, server: &Server, entry: &Mod) -> Result<Store, Error> {
    mods::install_with(
        &quick(server.door),
        data,
        entry,
        &Cancel::default(),
        &mut |_| {},
    )
}

#[test]
fn each_download_is_pinned_and_only_the_named_members_are_published() {
    let root = Scratch::new("mod-members");
    let data = data(&root);
    let members = [
        ("light.dll", file(b"library", 0o644)),
        ("prefs", folder()),
        ("prefs/default.ini", file(b"setting", 0o644)),
        ("other.asi", file(b"not installed", 0o644)),
    ];
    for (kind, archive) in [
        (Kind::Zip, zip(&members)),
        (Kind::Tar, tar(&members)),
        (Kind::TarGz, tar_gz(&members)),
    ] {
        let bytes = archive.clone();
        let server = Server::start(move |_, request, stream| match request.path.as_str() {
            "/gone" => server::head(stream, "404 Not Found", "Content-Length: 0\r\n"),
            "/other" => server::send_whole(stream, b"one"),
            _ => server::send_whole(stream, &bytes),
        });
        let mut entry = package(&server, &archive, kind, &["light.dll", "prefs/default.ini"]);
        entry.files[0]
            .file
            .addresses
            .insert(0, server.address("gone"));
        let mut extra = package(&server, b"one", Kind::Plain, &["other.dll"]);
        extra.files[0].file.addresses = vec![server.address("other")];
        entry.files.extend(extra.files);
        let store = install(&data, &server, &entry).unwrap();
        assert!(matches!(
            install(&data, &server, &entry),
            Err(Error::Installed)
        ));
        assert_eq!(
            server
                .requests()
                .into_iter()
                .map(|request| request.path)
                .collect::<Vec<_>>(),
            ["/gone", "/release", "/other"]
        );
        let [item] = store.installed() else {
            panic!("expected one installation")
        };
        assert!(item.enabled());
        assert!(!item.is_local());
        let package = item.folder(&data);
        assert_eq!(fs::read(package.join("light.dll")).unwrap(), b"library");
        assert_eq!(
            fs::read(package.join("prefs/default.ini")).unwrap(),
            b"setting"
        );
        assert_eq!(fs::read(package.join("other.dll")).unwrap(), b"one");
        assert!(!package.join("other.asi").try_exists().unwrap());
        let off = mods::set_enabled(&data, item, false).unwrap();
        assert_eq!(fs::read(package.join("light.dll")).unwrap(), b"library");
        let back = mods::set_enabled(&data, &off.installed()[0], true).unwrap();
        assert_eq!(back, store);
        assert_eq!(server.starts(), [0, 0, 0]);
        mods::remove(&data, item).unwrap();
        assert!(!package.try_exists().unwrap());
    }
}

#[test]
fn pinned_downloads_stay_pinned_after_local_import() {
    let root = Scratch::new("mod-pins");
    let data = data(&root);
    let local = root.join("light");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("mine.dll"), b"mine").unwrap();
    let before = mods::inspect(&local)
        .unwrap()
        .import(&data, &Cancel::default())
        .unwrap();
    let server = Server::of(b"actual");
    let wrong = package(&server, b"pinned", Kind::Plain, &["kit.asi"]);
    assert!(matches!(
        install(&data, &server, &wrong),
        Err(Error::Download(FetchError::WrongSha256 { .. }))
    ));
    let short = package(&server, b"short", Kind::Plain, &["kit.asi"]);
    assert!(matches!(
        install(&data, &server, &short),
        Err(Error::Download(FetchError::WrongSize { .. }))
    ));
    assert_eq!(Store::read(data.path()).unwrap(), before);
    assert_eq!(
        fs::read(before.installed()[0].folder(&data).join("mine.dll")).unwrap(),
        b"mine"
    );
}

#[test]
fn a_replacement_after_verification_cannot_supply_a_plain_file_or_an_archive() {
    let root = Scratch::new("mod-replacement");
    let data = data(&root);
    for (kind, good, other) in [
        (Kind::Plain, b"one".to_vec(), b"two".to_vec()),
        (
            Kind::Tar,
            tar(&[("kit.asi", file(b"one", 0o644))]),
            tar(&[("kit.asi", file(b"two", 0o644))]),
        ),
    ] {
        let server = Server::of(&good);
        let entry = package(&server, &good, kind, &["kit.asi"]);
        let path = data.path().join(format!(
            "tools/.mods/.{}.work/download",
            super::sha256(&good)
        ));
        let mut changed = false;
        let result = mods::install_with(
            &quick(server.door),
            &data,
            &entry,
            &Cancel::default(),
            &mut |progress| {
                if progress.step == super::Step::Checking
                    && progress.done == progress.total
                    && !changed
                {
                    fs::rename(&path, root.join("verified")).unwrap();
                    fs::write(&path, &other).unwrap();
                    changed = true;
                }
            },
        );
        assert!(changed);
        assert!(matches!(result, Err(Error::Changed)), "{result:?}");
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
        assert_eq!(fs::read(root.join("verified")).unwrap(), good);
    }
}

#[test]
fn replacing_the_store_during_a_download_never_redirects_publication_or_cleanup() {
    let root = Scratch::new("mod-store-move");
    let data = data(&root);
    let server = Server::of(b"first");
    let entry = package(&server, b"first", Kind::Plain, &["kit.asi"]);
    let store = data.path().join("tools/.mods");
    let moved = root.join("moved");
    let mut replacement = None;
    let result = mods::install_with(
        &quick(server.door),
        &data,
        &entry,
        &Cancel::default(),
        &mut |progress| {
            if progress.step == super::Step::Checking
                && progress.done == progress.total
                && replacement.is_none()
            {
                fs::rename(&store, &moved).unwrap();
                let slot = fs::read_dir(&moved)
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name())
                    .find(|name| name.to_str().unwrap().starts_with("pkg-"))
                    .unwrap();
                let folder = store.join(slot);
                fs::create_dir_all(&folder).unwrap();
                fs::write(folder.join("keep"), b"not a mod").unwrap();
                replacement = Some(folder);
            }
        },
    );
    result.unwrap_err();
    assert_eq!(
        fs::read(replacement.unwrap().join("keep")).unwrap(),
        b"not a mod"
    );
    assert!(!store.join("current").try_exists().unwrap());
    assert!(!moved.join("current").try_exists().unwrap());
}

#[test]
fn a_tools_folder_that_changes_during_a_download_gets_no_mod() {
    for (replaced, chained) in [(false, false), (true, false), (false, true), (true, true)] {
        let root = Scratch::new("mod-tools-move");
        let data = data(&root);
        let place = root.canonicalize().unwrap();
        let [first, second, aside] = ["first", "second", "aside"].map(|name| place.join(name));
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(second.join(".mods")).unwrap();
        fs::write(second.join(".mods/keep"), b"not a mod").unwrap();
        let link = data.path().join("tools");
        let hop = place.join("hop");
        if chained {
            std::os::unix::fs::symlink(&hop, &link).unwrap();
            std::os::unix::fs::symlink(&first, &hop).unwrap();
        } else {
            std::os::unix::fs::symlink(&first, &link).unwrap();
        }
        let server = Server::of(b"first");
        let entry = package(&server, b"first", Kind::Plain, &["kit.asi"]);
        let mut moved = false;
        let result = mods::install_with(
            &quick(server.door),
            &data,
            &entry,
            &Cancel::default(),
            &mut |progress| {
                if progress.step == super::Step::Checking
                    && progress.done == progress.total
                    && !moved
                {
                    if replaced {
                        fs::rename(&first, &aside).unwrap();
                        fs::rename(&second, &first).unwrap();
                    } else if chained {
                        fs::remove_file(&hop).unwrap();
                        std::os::unix::fs::symlink(&second, &hop).unwrap();
                    } else {
                        fs::remove_file(&link).unwrap();
                        std::os::unix::fs::symlink(&second, &link).unwrap();
                    }
                    moved = true;
                }
            },
        );
        assert!(moved);
        result.unwrap_err();
        let (checked, other) = if replaced {
            (&aside, &first)
        } else {
            (&first, &second)
        };
        assert_eq!(fs::read(other.join(".mods/keep")).unwrap(), b"not a mod");
        assert_eq!(fs::read_dir(other.join(".mods")).unwrap().count(), 1);
        assert!(!checked.join(".mods/current").try_exists().unwrap());
        fs::remove_dir_all(other).unwrap();
        fs::rename(checked, other).unwrap();
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
        let store = install(&data, &server, &entry).unwrap();
        assert_eq!(
            fs::read(store.installed()[0].folder(&data).join("kit.asi")).unwrap(),
            b"first"
        );
    }
}

/// A listed mod is the bytes its list pinned: an edit of the person's stops every start until the
/// mod is off or gone, and neither of these ways out is refused.
#[test]
fn an_edited_listed_mod_never_loads_and_can_be_switched_off_removed_and_installed_again() {
    let root = Scratch::new("mod-edited");
    let data = data(&root);
    let server = Server::of(b"pinned");
    let entry = package(&server, b"pinned", Kind::Plain, &["kit.asi"]);
    let local = root.join("other.dll");
    fs::write(&local, b"other").unwrap();
    let view = || mods::active(&mods::Tools::find(data.path()).unwrap());
    let import = || {
        mods::inspect(&local)
            .unwrap()
            .import(&data, &Cancel::default())
    };
    let edited = |name: &str| name == "Light";
    for bytes in [b"edited".as_slice(), b"", b"pinned and more"] {
        let on = install(&data, &server, &entry).unwrap();
        let item = &on.installed()[0];
        let file = item.folder(&data).join("kit.asi");
        fs::write(&file, bytes).unwrap();
        assert!(matches!(view(), Err(Error::Edited(name)) if edited(&name)));
        assert!(matches!(import(), Err(Error::Edited(name)) if edited(&name)));
        assert_eq!(Store::read(data.path()).unwrap(), on);
        let off = mods::set_enabled(&data, item, false).unwrap();
        let there = view().unwrap().unwrap();
        assert_eq!(fs::read_dir(&there).unwrap().count(), 0);
        let item = &off.installed()[0];
        assert!(matches!(
            mods::set_enabled(&data, item, true),
            Err(Error::Edited(name)) if edited(&name)
        ));
        assert_eq!(fs::read(&file).unwrap(), bytes);
        assert_eq!(mods::remove(&data, item).unwrap(), Store::default());
        assert!(!file.try_exists().unwrap());
        let again = install(&data, &server, &entry).unwrap();
        assert_eq!(fs::read(there.join("kit.asi")).unwrap(), b"pinned");
        let file = again.installed()[0].folder(&data).join("kit.asi");
        fs::write(&file, bytes).unwrap();
        // Removed while it is on.
        assert_eq!(
            mods::remove(&data, &again.installed()[0]).unwrap(),
            Store::default()
        );
        assert_eq!(fs::read_dir(view().unwrap().unwrap()).unwrap().count(), 0);
    }
    let on = install(&data, &server, &entry).unwrap();
    let extra = on.installed()[0].folder(&data).join("notes.txt");
    fs::write(&extra, b"mine").unwrap();
    assert!(matches!(view(), Err(Error::Stray(path)) if path == extra));
    fs::rename(&extra, root.join("notes.txt")).unwrap();
    let there = view().unwrap().unwrap();
    assert_eq!(fs::read(there.join("kit.asi")).unwrap(), b"pinned");
}

/// Each of two changed mods must not be what keeps the other one on.
#[test]
fn two_edited_listed_mods_can_both_be_switched_off() {
    let root = Scratch::new("mods-edited");
    let data = data(&root);
    let server = Server::of(b"pinned");
    let mut entry = package(&server, b"pinned", Kind::Plain, &["kit.asi"]);
    install(&data, &server, &entry).unwrap();
    entry.id = "second".to_owned();
    entry.files[0].installed = vec!["set.asi".to_owned()];
    let mut store = install(&data, &server, &entry).unwrap();
    for (item, name) in store.installed().iter().zip(["kit.asi", "set.asi"]) {
        fs::write(item.folder(&data).join(name), b"edited").unwrap();
    }
    for index in [0, 1] {
        let item = store.installed()[index].clone();
        store = mods::set_enabled(&data, &item, false).unwrap();
    }
    assert!(store.installed().iter().all(|item| !item.enabled()));
    let tools = mods::Tools::find(data.path()).unwrap();
    let view = mods::active(&tools).unwrap().unwrap();
    assert_eq!(fs::read_dir(view).unwrap().count(), 0);
}

#[test]
fn a_replaced_game_lock_stops_publication() {
    let root = Scratch::new("mod-lock-move");
    let data = data(&root);
    let server = Server::of(b"first");
    let entry = package(&server, b"first", Kind::Plain, &["kit.asi"]);
    let lock = data.path().join("game.lock");
    let mut held = None;
    let result = mods::install_with(
        &quick(server.door),
        &data,
        &entry,
        &Cancel::default(),
        &mut |progress| {
            if progress.step == super::Step::Checking && held.is_none() {
                fs::rename(&lock, root.join("old-lock")).unwrap();
                let file = fs::File::create_new(&lock).unwrap();
                file.try_lock().unwrap();
                held = Some(file);
            }
        },
    );
    assert!(held.is_some());
    assert!(matches!(result, Err(Error::GameState(_))));
    assert_eq!(Store::read(data.path()).unwrap(), Store::default());
}

#[test]
fn a_new_attempt_resumes_from_the_last_byte_of_the_cut_attempt() {
    let root = Scratch::new("mod-cut");
    let data = data(&root);
    let cut = Arc::new(AtomicBool::new(true));
    let cutting = Arc::clone(&cut);
    let file = b"0123456789abcdefghij";
    let server = Server::start(move |_, request, stream| {
        server::send_file(
            stream,
            request,
            file,
            "\"v1\"",
            cutting.load(Ordering::Acquire).then_some(2),
        )
    });
    let entry = package(&server, file, Kind::Plain, &["kit.asi"]);
    assert!(matches!(
        install(&data, &server, &entry),
        Err(Error::Download(FetchError::Cut { received: 6, .. }))
    ));
    assert_eq!(Store::read(data.path()).unwrap(), Store::default());
    let before = server.requests().len();
    cut.store(false, Ordering::Release);
    let store = install(&data, &server, &entry).unwrap();
    assert_eq!(&server.starts()[before..], &[6]);
    assert_eq!(
        fs::read(store.installed()[0].folder(&data).join("kit.asi")).unwrap(),
        file
    );
}

#[test]
fn pax_and_long_members_install_exactly() {
    let root = Scratch::new("mod-pax-long");
    let data = data(&root);
    let long = format!("{}/inside.dll", "a".repeat(110));
    let mut archive = tar::Builder::new(Vec::new());
    let mut pax = tar::Header::new_ustar();
    pax.set_entry_type(EntryType::XGlobalHeader);
    pax.set_mode(0o644);
    pax.set_size(0);
    let fields = pax.as_ustar_mut().expect("a ustar header");
    fields.name[..17].copy_from_slice(b"pax_global_header");
    pax.set_cksum();
    archive
        .append(&pax, &b""[..])
        .expect("pack the global header");
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(EntryType::Regular);
    header.set_mode(0o644);
    header.set_size(5);
    archive
        .append_data(&mut header, "kit.dll", &b"short"[..])
        .expect("pack the short member");
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(EntryType::Regular);
    header.set_mode(0o644);
    header.set_size(9);
    archive
        .append_data(&mut header, long.as_str(), &b"insideval"[..])
        .expect("pack the long member");
    let archive = archive.into_inner().expect("end the archive");
    let server = Server::of(&archive);
    let names = ["kit.dll", long.as_str()];
    let entry = package(&server, &archive, Kind::Tar, &names);
    let store = install(&data, &server, &entry).unwrap();
    let [item] = store.installed() else {
        panic!("expected one installation")
    };
    let package = item.folder(&data);
    assert_eq!(fs::read(package.join("kit.dll")).unwrap(), b"short");
    assert_eq!(fs::read(package.join(&long)).unwrap(), b"insideval");
}

#[test]
fn plain_publication_needs_only_download_space_and_never_replaces_a_file() {
    use crate::engine::mods::publish::fault;
    use rustix::fs::RenameFlags;
    use rustix::io::Errno;

    let root = Scratch::new("plain-publication");
    let data = data(&root);
    let server = Server::of(b"exact");
    let entry = package(&server, b"exact", Kind::Plain, &["kit.dll"]);
    let limit = &super::super::download::SPACE;
    limit.set(Some(4));
    assert!(matches!(
        install(&data, &server, &entry),
        Err(Error::Download(FetchError::NoSpace { missing: 1, .. }))
    ));
    limit.set(Some(5));
    let archive = package(&server, b"exact", Kind::Tar, &["kit.dll"]);
    assert!(matches!(
        install(&data, &server, &archive),
        Err(Error::Download(FetchError::NoSpace { missing: 5, .. }))
    ));
    fault::deny(RenameFlags::NOREPLACE, Errno::INVAL);
    let installed = install(&data, &server, &entry).unwrap();
    assert_eq!(fault::hits(), RenameFlags::NOREPLACE);
    assert_eq!(fault::plain_hits(), 1);
    let item = &installed.installed()[0];
    assert_eq!(
        fs::read(item.folder(&data).join("kit.dll")).unwrap(),
        b"exact"
    );
    assert_eq!(
        fs::read(data.path().join("tools/.mods/current/active/kit.dll")).unwrap(),
        b"exact"
    );
    let off = mods::set_enabled(&data, item, false).unwrap();
    assert_eq!(
        mods::set_enabled(&data, &off.installed()[0], true).unwrap(),
        installed
    );
    assert_eq!(server.starts(), [0]);
    mods::remove(&data, item).unwrap();
    let dest = root.join("dest");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("kit.dll"), b"keep").unwrap();
    let change = super::super::mod_files(
        &quick(server.door),
        &data.path().join("tools/.mods"),
        &dest,
        &entry,
        &Cancel::default(),
        &mut |_| {},
    );
    assert!(matches!(change, Err(Error::File(e)) if e.kind() == std::io::ErrorKind::AlreadyExists));
    assert_eq!(fault::plain_hits(), 1);
    assert_eq!(fs::read(dest.join("kit.dll")).unwrap(), b"keep");
    assert_eq!(Store::read(data.path()).unwrap(), Store::default());
}

#[test]
fn tar_extensions_are_bounded_before_the_member_and_its_overrides_count() {
    static TOO_LARGE: [u8; 65_537] = [b'a'; 65_537];
    let root = Scratch::new("mod-extensions");
    let data = data(&root);
    let body = file(b"good", 0o644);
    let header = |bytes: &'static [u8]| (EntryType::XHeader, 0o644, bytes, "");
    let local = tar_gz(&[("header", header(b"16 path=kit.dll\n")), ("short", body)]);
    let server = Server::of(&local);
    let entry = package(&server, &local, Kind::TarGz, &["kit.dll"]);
    let before = install(&data, &server, &entry).unwrap();
    let folder = before.installed()[0].folder(&data);
    assert_eq!(fs::read(folder.join("kit.dll")).unwrap(), b"good");
    assert!(!folder.join("short").try_exists().unwrap());
    for kind in [
        EntryType::XHeader,
        EntryType::XGlobalHeader,
        EntryType::GNULongName,
        EntryType::GNULongLink,
    ] {
        let archive = tar_gz(&[("header", (kind, 0o644, &TOO_LARGE, "")), ("kit.dll", body)]);
        let server = Server::of(&archive);
        let entry = package(&server, &archive, Kind::TarGz, &["kit.dll"]);
        assert!(matches!(install(&data, &server, &entry), Err(Error::Limit)));
        assert_eq!(Store::read(data.path()).unwrap(), before);
    }
    for extension in [
        header(b"17 path=../x.dll\n"),
        header(b"9 size=2\n"),
        header(b"bogus\n"),
        header(b"16 path=kit.dll\n16 path=kit.dll\n"),
        header(b"16 path=kit.dll\n\n"),
        (EntryType::GNULongLink, 0o644, b"alias", ""),
    ] {
        let archive = tar(&[("header", extension), ("kit.dll", body)]);
        let server = Server::of(&archive);
        let entry = package(&server, &archive, Kind::Tar, &["kit.dll"]);
        install(&data, &server, &entry).unwrap_err();
        assert_eq!(Store::read(data.path()).unwrap(), before);
    }
    let global = (EntryType::XGlobalHeader, 0o644, b"".as_slice(), "");
    let mut entries = vec![("global", global); 4096];
    entries.push(("kit.dll", body));
    let archive = tar_gz(&entries);
    let server = Server::of(&archive);
    let entry = package(&server, &archive, Kind::TarGz, &["kit.dll"]);
    assert!(matches!(install(&data, &server, &entry), Err(Error::Limit)));
    assert_eq!(Store::read(data.path()).unwrap(), before);
}

#[test]
fn missing_ambiguous_and_special_members_leave_no_partial_install() {
    let root = Scratch::new("mod-bad");
    let data = data(&root);
    let plain = file(b"content", 0o644);
    for (name, packed) in [
        ("absent", plain),
        ("bad", link("kit.dll")),
        ("bad", second_name("kit.dll")),
        ("bad", (EntryType::Fifo, 0o600, b"".as_slice(), "")),
        ("kit.dll", plain),
        ("KIT.dll", plain),
        ("../outside", plain),
        ("/absolute", plain),
        ("COM1.dll", plain),
        ("a./file", plain),
        ("bad\u{202e}.txt", plain),
        ("deep/a/b/c/d/e/f/g/h/i/j/k/l/m/n/o/p", plain),
    ] {
        let archive = tar(&[("kit.dll", plain), (name, packed)]);
        let server = Server::of(&archive);
        let names = if name == "absent" {
            vec!["kit.dll", "missing"]
        } else {
            vec!["kit.dll"]
        };
        let entry = package(&server, &archive, Kind::Tar, &names);
        install(&data, &server, &entry).unwrap_err();
        assert_eq!(
            Store::read(data.path()).unwrap(),
            Store::default(),
            "{name:?}"
        );
    }
    for name in ["..\\outside", "C:\\outside", "Kit.dll", "bad "] {
        let archive = zip(&[("kit.dll", plain), (name, plain)]);
        let server = Server::of(&archive);
        let entry = package(&server, &archive, Kind::Zip, &["kit.dll"]);
        install(&data, &server, &entry).unwrap_err();
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
    }
}

#[test]
fn within_installs_the_bytes_from_below_its_folder() {
    let root = Scratch::new("mod-within");
    let data = data(&root);
    let members = [
        ("mods/a.asi", file(b"below-code", 0o644)),
        ("mods/a/x.txt", file(b"below-data", 0o644)),
        ("a.asi", file(b"top-code", 0o644)),
        ("readme.txt", file(b"notes", 0o644)),
    ];
    let backslashes = [
        ("mods\\a.asi", file(b"below-code", 0o644)),
        ("mods\\a\\x.txt", file(b"below-data", 0o644)),
        ("a.asi", file(b"top-code", 0o644)),
        ("readme.txt", file(b"notes", 0o644)),
    ];
    for (kind, archive) in [
        (Kind::Zip, zip(&members)),
        (Kind::Zip, zip(&backslashes)),
        (Kind::Tar, tar(&members)),
        (Kind::TarGz, tar_gz(&members)),
    ] {
        let server = Server::of(&archive);
        let mut entry = package(&server, &archive, kind, &["a.asi", "a/x.txt"]);
        entry.files[0].within = Some("mods/".to_owned());
        let store = install(&data, &server, &entry).unwrap();
        let [item] = store.installed() else {
            panic!("expected one installation")
        };
        let package = item.folder(&data);
        assert_eq!(fs::read(package.join("a.asi")).unwrap(), b"below-code");
        assert_eq!(fs::read(package.join("a/x.txt")).unwrap(), b"below-data");
        assert!(!package.join("mods").try_exists().unwrap());
        assert!(!package.join("readme.txt").try_exists().unwrap());
        mods::remove(&data, item).unwrap();
    }
}

#[test]
fn an_unsafe_or_missing_within_leaves_nothing_behind() {
    let root = Scratch::new("mod-within-bad");
    let data = data(&root);
    let archive = zip(&[
        ("mods/a.asi", file(b"code", 0o644)),
        ("readme.txt", file(b"notes", 0o644)),
    ]);
    let store_root = data.path().join("tools/.mods");
    for within in ["../mods/", "/mods/", "mods"] {
        let server = Server::of(&archive);
        let mut entry = package(&server, &archive, Kind::Zip, &["a.asi"]);
        entry.files[0].within = Some(within.to_owned());
        assert!(matches!(
            install(&data, &server, &entry),
            Err(Error::Package)
        ));
        assert_eq!(Store::read(data.path()).unwrap(), Store::default());
        assert!(server.requests().is_empty(), "{within}");
        if store_root.try_exists().unwrap() {
            assert_eq!(fs::read_dir(&store_root).unwrap().count(), 0, "{within}");
        }
    }
    let server = Server::of(&archive);
    let mut entry = package(&server, &archive, Kind::Zip, &["a.asi"]);
    entry.files[0].within = Some("bin/".to_owned());
    assert!(matches!(
        install(&data, &server, &entry),
        Err(Error::Package)
    ));
    assert_eq!(Store::read(data.path()).unwrap(), Store::default());
    assert!(!server.requests().is_empty());
    assert_eq!(fs::read_dir(&store_root).unwrap().count(), 0);
}

/// The package the launcher of `e13b12f` wrote for [`two_file_entry`], measured on its code
/// before the pin became a set.
const LEGACY_PIN: &str = "88cfd462e11701d17cf2056cb0f62a2ee17e0349549352c6440048e52fbc51a1";

fn two_file_server() -> Server {
    Server::start(|_, request, stream| match request.path.as_str() {
        "/first" => server::send_whole(stream, b"first"),
        _ => server::send_whole(stream, b"second"),
    })
}

fn two_file_entry(server: &Server, reversed: bool) -> Mod {
    let part = |path: &str, bytes: &[u8], name: &str| ModFile {
        file: list::File {
            addresses: vec![server.address(path)],
            kind: Kind::Plain,
            size: bytes.len() as u64,
            sha256: digest::digest(&digest::SHA256, bytes)
                .as_ref()
                .try_into()
                .unwrap(),
        },
        installed: vec![name.to_owned()],
        within: None,
    };
    let mut files = vec![
        part("first", b"first", "a.asi"),
        part("second", b"second", "b.dll"),
    ];
    if reversed {
        files.reverse();
    }
    Mod {
        id: "light".to_owned(),
        name: "Light".to_owned(),
        line: "Light kit".to_owned(),
        credits: "Samples".to_owned(),
        licence: "MIT".to_owned(),
        group: None,
        maker: None,
        tested: false,
        needs: vec![],
        files,
    }
}

#[test]
fn a_record_of_e13b12f_still_matches_an_entry_without_within() {
    let root = Scratch::new("legacy-pin");
    let data = data(&root);
    let server = two_file_server();
    let entry = two_file_entry(&server, false);
    let store = install(&data, &server, &entry).unwrap();
    assert_eq!(store.installed().len(), 1);
    assert!(store.installed()[0].matches(&entry));
    let index = data.path().join("tools/.mods/current/installed.json");
    let text = fs::read_to_string(&index).unwrap();
    let start = text.find("\"package\":\"").expect("a package pin") + "\"package\":\"".len();
    let end = start + 64;
    let old = format!("{}{LEGACY_PIN}{}", &text[..start], &text[end..]);
    fs::write(&index, old).unwrap();
    let store = Store::read(data.path()).unwrap();
    assert!(store.installed()[0].matches(&entry));
    assert!(matches!(
        install(&data, &server, &entry),
        Err(Error::Installed)
    ));
}

#[test]
fn a_pin_ignores_the_order_of_files_and_installed_paths() {
    let root = Scratch::new("pin-order");
    let data = data(&root);
    let server = two_file_server();
    let entry = two_file_entry(&server, false);
    let store = install(&data, &server, &entry).unwrap();
    assert!(store.installed()[0].matches(&two_file_entry(&server, true)));

    let members = [
        ("x.asi", file(b"code", 0o644)),
        ("y.ini", file(b"data", 0o644)),
    ];
    let archive = tar(&members);
    let server = Server::of(&archive);
    let mut first = package(&server, &archive, Kind::Tar, &["x.asi", "y.ini"]);
    first.id = "other".to_owned();
    install(&data, &server, &first).unwrap();
    let mut reordered = first.clone();
    reordered.files[0].installed.reverse();
    let mut moved = first;
    moved.files[0].within = Some("sub/".to_owned());
    let store = Store::read(data.path()).unwrap();
    assert!(
        store
            .installed()
            .iter()
            .any(|item| item.matches(&reordered))
    );
    assert!(!store.installed().iter().any(|item| item.matches(&moved)));
}
