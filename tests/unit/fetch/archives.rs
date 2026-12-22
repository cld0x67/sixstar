//! Archives as makers pack them, and as they should not.

use std::io::{Cursor, Write};

use flate2::Compression;
use flate2::write::GzEncoder;
use lzma_rust2::{XzOptions, XzWriter};
use ruzstd::encoding::{CompressionLevel, compress_to_vec};
use tar::{EntryType, Header};
use zip::write::SimpleFileOptions;

use super::*;

/// A cabinet with two members, packed with LZX in one block of each compressed kind and unpacked
/// by `cabextract` 1.11 to the two SHA-256 in `one_member_comes_out_of_a_cabinet`.
const CABINET: &str = "\
4d5343460000000068020000000000002c000000000000000301010002000000341200005c0000000200031078000000\
0000000000008b5b0060200066696c3030303100409c00007800000000008b5b0060200066696c3030303200d7845ad8\
f2010080051005dc00000000253200000e420f665bfa03c699c815ce1644f9fd00620000480000ca6ee0ff18f6636d3f\
2996b0612b4a8b8be28ad41d9f529f22e72227ca3e2c1cc17b2ad81f14ec76ecff3e24fd0000000066040800126810d8\
852be0a220a0e85c709141a04428ed5bbf719cff7c02e47aa2aeb4c65d4e167991236ddbfba2c3f050230249592b686f\
c5d656cb4463deb796d7b7b3e126e6c89b1cad95fd46a2b787b0872268b80dc997736a21978c9dd5726eae089ade040f\
7bdf4db49af277d7b5e2bee2140bc134715a78364a4ee1ef4d72f31e972bdeb64f8ab384df5d6fac1a3efac3d66f75ec\
ebc433bd3bf3c6b3e8688a6eece2531138c58cde7c765e16bd47c5844e27fc75e08cec81945f823947fa3edd29d8eba4\
76b4365c6199dd9e9c6272cfd3bd6b6ed5b603f9bb57f4295f656a8070e353ce902bad6c3aa3f06c82bd9a357edc7fa5\
ab91bad74ae8937875303d7a7a67fd15a71537868acce9bf912eab694d14bd0cff8fea533c8d84b96dca56cfb2b395c6\
0db8e91c29ea7e40c03b20d9d20004b70a80000520010190a0402400d20d4001a06c2400001214280400408202050080\
3790c44f7d00dbf0b66d00200000000000002100fffff8ff0c0c00000000000042081f3dbe8feffb8090000800000000\
0640f920f9b3f1e710f8061c0430061e001b0142208c0a0a581d0a00b81c10026030400880310050";

/// One entry: its kind, its mode, its content and where it links to.
pub(super) type Packed = (EntryType, u32, &'static [u8], &'static str);

pub(super) fn file(content: &'static [u8], mode: u32) -> Packed {
    (EntryType::Regular, mode, content, "")
}

pub(super) fn folder() -> Packed {
    (EntryType::Directory, 0o755, b"", "")
}

#[cfg(unix)]
pub(super) fn link(target: &'static str) -> Packed {
    (EntryType::Symlink, 0o777, b"", target)
}

pub(super) fn second_name(of: &'static str) -> Packed {
    (EntryType::Link, 0o644, b"", of)
}

/// Writes the names as they are, where the tar crate would refuse or mend a bad one.
pub(super) fn tar(entries: &[(&str, Packed)]) -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    for (name, (kind, mode, content, target)) in entries {
        let mut header = Header::new_ustar();
        header.set_entry_type(*kind);
        header.set_mode(*mode);
        header.set_size(content.len() as u64);
        let fields = header.as_ustar_mut().expect("a ustar header");
        fields.name[..name.len()].copy_from_slice(name.as_bytes());
        fields.linkname[..target.len()].copy_from_slice(target.as_bytes());
        header.set_cksum();
        archive.append(&header, *content).expect("pack an entry");
    }
    archive.into_inner().expect("end the archive")
}

fn gzip(content: &[u8]) -> Vec<u8> {
    let mut packed = GzEncoder::new(Vec::new(), Compression::default());
    packed.write_all(content).expect("pack");
    packed.finish().expect("end the archive")
}

pub(super) fn tar_gz(entries: &[(&str, Packed)]) -> Vec<u8> {
    gzip(&tar(entries))
}

fn xz(content: &[u8]) -> Vec<u8> {
    let mut packed = XzWriter::new(Vec::new(), XzOptions::with_preset(1)).expect("an xz writer");
    packed.write_all(content).expect("pack");
    packed.finish().expect("end the archive")
}

fn zstd(content: &[u8]) -> Vec<u8> {
    compress_to_vec(content, CompressionLevel::Fastest)
}

pub(super) fn zip(entries: &[(&str, Packed)]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, (kind, mode, content, target)) in entries {
        let options = SimpleFileOptions::default().unix_permissions(*mode);
        match kind {
            EntryType::Directory => archive.add_directory(*name, options),
            EntryType::Symlink => archive.add_symlink(*name, *target, options),
            _ => archive
                .start_file(*name, options)
                .and_then(|()| Ok(archive.write_all(content)?)),
        }
        .expect("pack an entry");
    }
    archive.finish().expect("end the archive").into_inner()
}

fn fetch_archive(data: &Path, kind: Kind, archive: &[u8]) -> Result<PathBuf, FetchError> {
    let server = Server::of(archive);
    let package = package("2.0", kind, archive, &[server.address("archive")]);
    fetch_quick(data, &package, server.door)
}

// Its archives hold symlinks, which Windows cannot make without a privilege it gives no normal
// program; `an_archive_of_files_folders_and_hard_links_comes_out_as_it_was_packed` covers the
// Windows side of the unpacking.
#[cfg(unix)]
#[test]
fn an_archive_comes_out_as_it_was_packed() {
    // Larger than any buffer on the way, and the same in every format.
    let large: &'static [u8] = noise(700_000).leak();
    let entries: &[(&str, Packed)] = &[
        ("./", folder()),
        ("./top/", folder()),
        ("./top/empty/", folder()),
        ("./top/run", file(b"run me", 0o755)),
        ("./top/read only", file(b"notes", 0o444)),
        ("./top/large", file(large, 0o644)),
        ("./deep/below/file", file(b"", 0o600)),
        ("./top/set-ids", file(b"ids", 0o6755)),
        ("./top/down", link("../deep/below/file")),
        ("./top/nowhere", link("missing/../also missing")),
        ("./top/through", link("../short/file")),
        ("./short", link("deep/below")),
        ("./here", link(".")),
    ];
    let mut whole = expected_tree(&[
        ("deep", "folder"),
        ("deep/below", "folder"),
        ("deep/below/file", "644 "),
        ("here", "link ."),
        ("short", "link deep/below"),
        ("top", "folder"),
        ("top/down", "link ../deep/below/file"),
        ("top/empty", "folder"),
        ("top/nowhere", "link missing/../also missing"),
        ("top/read only", "644 notes"),
        ("top/run", "755 run me"),
        ("top/set-ids", "755 ids"),
        ("top/through", "link ../short/file"),
    ]);
    let content = format!("644 {}", String::from_utf8_lossy(large));
    whole.insert("top/large".to_owned(), content);

    let packed = tar(entries);
    let (first, second) = packed.split_at(packed.len() / 2);
    let pieced = |pack: fn(&[u8]) -> Vec<u8>| [pack(first), pack(second)].concat();
    // A frame that says nothing, as some packers put between the others.
    let skipped = b"\x50\x2a\x4d\x18\x04\x00\x00\x00skip".to_vec();
    let formats = [
        ("zip", Kind::Zip, zip(&entries[1..])),
        ("tar", Kind::Tar, packed.clone()),
        ("gzip", Kind::TarGz, gzip(&packed)),
        ("gzip in two members", Kind::TarGz, pieced(gzip)),
        ("xz", Kind::TarXz, xz(&packed)),
        ("xz in two streams", Kind::TarXz, pieced(xz)),
        ("zstd", Kind::TarZst, zstd(&packed)),
        (
            "zstd in two frames",
            Kind::TarZst,
            [skipped.clone(), zstd(first), skipped, zstd(second)].concat(),
        ),
    ];
    for (format, kind, archive) in formats {
        let data = Scratch::new("packed");
        let server = Server::of(&archive);
        let package = package("2.0", kind, &archive, &[server.address("archive")]);
        let mut seen = Vec::new();
        let folder = fetch_with(
            &quick(server.door),
            &data,
            &package,
            Existing::Trust,
            &Cancel::default(),
            &mut |progress| {
                if progress.step == Step::Unpacking {
                    seen.push((progress.done, progress.total));
                }
            },
        )
        .unwrap_or_else(|error| panic!("{format}: {error}"));
        assert!(tree(&folder) == whole, "{format}");
        assert!(seen.is_sorted(), "{format}: {seen:?}");
        let size = archive.len() as u64;
        assert_eq!(seen.first(), Some(&(0, size)), "{format}");
        assert_eq!(seen.last(), Some(&(size, size)), "{format}");
        assert!(seen.len() > 5, "{format}: {seen:?}");
    }
}

/// What a Windows archive can hold, unpacked there: files, folders and a hard link. A symlink
/// needs a privilege Windows gives no normal program, so the archives that hold one run on Unix.
#[cfg(windows)]
#[test]
fn an_archive_of_files_folders_and_hard_links_comes_out_as_it_was_packed() {
    let entries: &[(&str, Packed)] = &[
        ("top/", folder()),
        ("top/run", file(b"run me", 0o755)),
        ("top/second", second_name("top/run")),
        ("notes", file(b"notes", 0o644)),
    ];
    for (format, kind, archive) in [
        ("tar", Kind::Tar, tar(entries)),
        ("gzip", Kind::TarGz, tar_gz(entries)),
    ] {
        let data = Scratch::new("packed-windows");
        let folder = fetch_archive(&data, kind, &archive)
            .unwrap_or_else(|error| panic!("{format}: {error}"));
        assert_eq!(
            tree(&folder),
            expected_tree(&[
                ("notes", "644 notes"),
                ("top", "folder"),
                ("top/run", "755 run me"),
                ("top/second", "755 run me"),
            ]),
            "{format}"
        );
    }
}

// Its archives hold symlinks, which Windows cannot make without a privilege it gives no normal
// program.
#[cfg(unix)]
#[test]
fn a_second_name_of_a_packed_file_comes_out_as_that_file() {
    let data = Scratch::new("hard-link");
    let archive = tar_gz(&[
        ("a/first", file(b"one file", 0o755)),
        ("second", second_name("./a/first")),
        ("a/link", link("first")),
        ("a/link too", second_name("a/link")),
        ("first", second_name("first")),
    ]);
    let result = fetch_archive(&data, Kind::TarGz, &archive);
    assert_refused(&result, "first", "a second name without a first");

    let archive = tar_gz(&[
        ("a/first", file(b"one file", 0o755)),
        ("second", second_name("./a/first")),
        ("a/link", link("first")),
        ("a/link too", second_name("a/link")),
        ("a/first", second_name("a/first")),
    ]);
    let folder = fetch_archive(&data, Kind::TarGz, &archive).expect("unpack the archive");
    assert_eq!(
        tree(&folder),
        expected_tree(&[
            ("a", "folder"),
            ("a/first", "755 one file"),
            ("a/link", "link first"),
            ("a/link too", "link first"),
            ("second", "755 one file"),
        ])
    );
}

// Its archives hold symlinks, which Windows cannot make without a privilege it gives no normal
// program.
#[cfg(unix)]
#[test]
fn the_later_of_two_entries_with_one_name_counts() {
    let data = Scratch::new("twice");
    let archive = tar_gz(&[
        ("file", file(b"first", 0o755)),
        ("same", second_name("file")),
        ("file", file(b"second", 0o644)),
        ("link", link("file")),
        ("link", file(b"a file now", 0o644)),
    ]);
    let folder = fetch_archive(&data, Kind::TarGz, &archive).expect("unpack the archive");
    assert_eq!(
        tree(&folder),
        expected_tree(&[
            ("file", "644 second"),
            ("link", "644 a file now"),
            ("same", "755 first"),
        ])
    );
}

#[track_caller]
fn assert_refused(result: &Result<PathBuf, FetchError>, entry: &str, what: &str) {
    let Err(FetchError::Archive {
        name,
        version,
        reason,
    }) = result
    else {
        panic!("{what}: {result:?}");
    };
    assert_eq!((name.as_str(), version.as_str()), ("tool", "2.0"), "{what}");
    let found = match reason {
        ArchiveError::Outside { entry }
        | ArchiveError::Clash { entry }
        | ArchiveError::Special { entry } => entry,
        other => panic!("{what}: {other}"),
    };
    assert_eq!(found, Path::new(entry), "{what}");
}

// Several of its cases pack symlinks, which Windows cannot make without a privilege it gives no
// normal program.
#[cfg(unix)]
#[test]
fn an_entry_that_would_land_outside_ends_the_unpacking() {
    /// What it is, the entry that is named, all entries, and whether a zip file can hold them too.
    type Case = (
        &'static str,
        &'static str,
        Vec<(&'static str, Packed)>,
        bool,
    );
    let evil = || file(b"evil", 0o644);
    let good = || ("good", file(b"good", 0o644));
    let cases: [Case; 19] = [
        (
            "an absolute name",
            "/evil",
            vec![good(), ("/evil", evil())],
            true,
        ),
        (
            "a name above",
            "../evil",
            vec![good(), ("../evil", evil())],
            true,
        ),
        (
            "a way up and down",
            "a/../../evil",
            vec![("a/../../evil", evil())],
            true,
        ),
        (
            "a way up that stays inside",
            "a/../b",
            vec![("a/../b", evil())],
            true,
        ),
        (
            "a folder above",
            "../evil",
            vec![("../evil", folder())],
            true,
        ),
        (
            "an absolute link",
            "out",
            vec![("out", link("/etc/hostname"))],
            true,
        ),
        (
            "a link above",
            "out",
            vec![good(), ("out", link("../evil"))],
            true,
        ),
        (
            "a link to just above",
            "a/out",
            vec![("a/out", link("../.."))],
            true,
        ),
        (
            "a link that leads out by way of another",
            "z",
            vec![("a/b/up", link("../..")), ("z", link("a/b/up/../evil"))],
            true,
        ),
        (
            "a file through a link that leads out",
            "out",
            vec![("out", link("/tmp")), ("out/evil", evil())],
            true,
        ),
        (
            "a file through a link that stays inside",
            "in",
            vec![
                ("real", folder()),
                ("in", link("real")),
                ("in/evil", evil()),
            ],
            true,
        ),
        (
            "a folder through a link",
            "in",
            vec![("in", link("real")), ("in/evil/", folder())],
            true,
        ),
        (
            "a file below a file",
            "good",
            vec![good(), ("good/evil", evil())],
            true,
        ),
        (
            "a file in place of a folder",
            "a",
            vec![("a/good", evil()), ("a", evil())],
            true,
        ),
        (
            "a second name of a file outside",
            "name",
            vec![("name", second_name("../../../../../../etc/hostname"))],
            false,
        ),
        (
            "a second name of an absolute file",
            "name",
            vec![("name", second_name("/etc/hostname"))],
            false,
        ),
        (
            "a second name of a folder",
            "name",
            vec![("a", folder()), ("name", second_name("a"))],
            false,
        ),
        (
            "a pipe",
            "pipe",
            vec![("pipe", (EntryType::Fifo, 0o644, b"", ""))],
            false,
        ),
        (
            "a device",
            "device",
            vec![("device", (EntryType::Char, 0o644, b"", ""))],
            false,
        ),
    ];
    for (what, entry, entries, in_zip) in cases {
        let mut formats = vec![(Kind::Tar, tar(&entries)), (Kind::TarGz, tar_gz(&entries))];
        if in_zip {
            formats.push((Kind::Zip, zip(&entries)));
        }
        for (kind, archive) in formats {
            let root = Scratch::new("outside");
            let data = root.join("data");
            fs::create_dir_all(&data).expect("make the data folder");
            let before = install(&data, "2.0", b"before");
            let what = format!("{what}, {kind:?}");
            let result = fetch_archive(&data, kind, &archive);
            assert_refused(&result, entry, &what);
            assert_eq!(
                tree(&before),
                expected_tree(&[("tool.bin", "644 before")]),
                "{what}"
            );
            assert_eq!(versions(&data), ["2.0"], "{what}");
            assert!(
                !data.join("tools/tool/.2.0.work/new").exists(),
                "{what}: half of it is left"
            );
            assert_eq!(
                fs::read_dir(&*root).expect("list the root").count(),
                1,
                "{what}: something lies beside the data folder"
            );
        }
    }
}

#[test]
fn a_zip_name_that_leads_up_by_a_backslash_is_refused() {
    let data = Scratch::new("backslash");
    let archive = zip(&[("..\\evil", file(b"evil", 0o644))]);
    let result = fetch_archive(&data, Kind::Zip, &archive);
    assert_refused(&result, "..\\evil", "a backslash");
}

/// Some makers pack zips with `\` between the parts of every name, as Windows writes paths.
#[test]
fn a_zip_with_backslashes_between_its_names_parts_unpacks_into_its_folders() {
    let data = Scratch::new("backslashes");
    let archive = zip(&[
        ("Wrapper4.2\\", folder()),
        ("Wrapper4.2\\bin\\", folder()),
        ("Wrapper4.2\\bin\\run.exe", file(b"run me", 0o755)),
        ("Wrapper4.2\\bin\\D3D12\\core.dll", file(b"core", 0o644)),
        ("Wrapper4.2\\notes.txt", file(b"notes", 0o644)),
        ("Wrapper4.2/mixed\\both.txt", file(b"both", 0o644)),
    ]);
    let files = fetch_archive(&data, Kind::Zip, &archive).expect("unpack the zip");
    // Windows keeps no executable mode, and the zip crate marks its archives DOS there.
    let run = if cfg!(unix) {
        "755 run me"
    } else {
        "644 run me"
    };
    assert_eq!(
        tree(&files),
        expected_tree(&[
            ("Wrapper4.2", "folder"),
            ("Wrapper4.2/bin", "folder"),
            ("Wrapper4.2/bin/D3D12", "folder"),
            ("Wrapper4.2/bin/D3D12/core.dll", "644 core"),
            ("Wrapper4.2/bin/run.exe", run),
            ("Wrapper4.2/mixed", "folder"),
            ("Wrapper4.2/mixed/both.txt", "644 both"),
            ("Wrapper4.2/notes.txt", "644 notes"),
        ])
    );

    for (what, name) in [
        ("a drive", "C:\\evil"),
        ("a drive without a separator after it", "C:evil"),
        ("a drive written with a slash", "C:/evil"),
        ("a root", "\\evil"),
        ("a share", "\\\\host\\share\\evil"),
        ("a way up below a folder", "Wrapper4.2\\..\\..\\evil"),
    ] {
        let root = Scratch::new("backslash-outside");
        let data = root.join("data");
        fs::create_dir_all(&data).expect("make the data folder");
        let before = install(&data, "2.0", b"before");
        let archive = zip(&[
            ("Wrapper4.2\\good.txt", file(b"good", 0o644)),
            (name, file(b"evil", 0o644)),
        ]);
        let result = fetch_archive(&data, Kind::Zip, &archive);
        assert_refused(&result, name, what);
        assert_eq!(
            tree(&before),
            expected_tree(&[("tool.bin", "644 before")]),
            "{what}"
        );
        assert_eq!(versions(&data), ["2.0"], "{what}");
        assert_eq!(
            fs::read_dir(&*root).expect("list the root").count(),
            1,
            "{what}: something lies beside the data folder"
        );
    }
}

#[test]
fn an_archive_that_cannot_be_read_says_so() {
    let content = noise(50_000).leak();
    let entries: &[(&str, Packed)] = &[("a", file(content, 0o644)), ("b", file(b"b", 0o644))];
    let packed = tar(entries);
    let garbage = || noise(5000);
    let half = |archive: Vec<u8>| archive[..archive.len() / 2].to_vec();
    let cases = [
        ("no zip", Kind::Zip, garbage()),
        ("half a zip", Kind::Zip, half(zip(entries))),
        ("no tar", Kind::Tar, garbage()),
        ("half a tar", Kind::Tar, half(packed.clone())),
        ("no gzip", Kind::TarGz, garbage()),
        ("half a gzip", Kind::TarGz, half(gzip(&packed))),
        ("no tar in gzip", Kind::TarGz, gzip(&garbage())),
        ("no xz", Kind::TarXz, garbage()),
        ("half an xz", Kind::TarXz, half(xz(&packed))),
        ("no zstd", Kind::TarZst, garbage()),
        ("half a zstd", Kind::TarZst, half(zstd(&packed))),
        (
            "no cabinet",
            Kind::CabinetMember {
                member: "fil0001".to_owned(),
                name: "a.dll".to_owned(),
                size: 120,
                sha256: sha256(b""),
            },
            garbage(),
        ),
    ];
    for (what, kind, archive) in cases {
        let data = Scratch::new("unreadable");
        let before = install(&data, "2.0", b"before");
        let result = fetch_archive(&data, kind, &archive);
        assert!(
            matches!(
                &result,
                Err(FetchError::Archive { reason: ArchiveError::Unreadable { detail }, .. })
                    if !detail.is_empty()
            ),
            "{what}: {result:?}"
        );
        assert_eq!(
            tree(&before),
            expected_tree(&[("tool.bin", "644 before")]),
            "{what}"
        );
    }
    for (what, kind, archive) in [
        ("an empty tar", Kind::Tar, tar(&[])),
        ("an empty tar in gzip", Kind::TarGz, tar_gz(&[])),
        ("an empty zip", Kind::Zip, zip(&[])),
        (
            "a zstd file without a frame",
            Kind::TarZst,
            b"\x50\x2a\x4d\x18\x00\x00\x00\x00".to_vec(),
        ),
    ] {
        let data = Scratch::new("empty");
        let result = fetch_archive(&data, kind, &archive);
        assert!(
            matches!(
                result,
                Err(FetchError::Archive {
                    reason: ArchiveError::Empty,
                    ..
                })
            ),
            "{what}: {result:?}"
        );
    }
}

fn cabinet() -> Vec<u8> {
    let (pairs, []) = CABINET.as_bytes().as_chunks::<2>() else {
        panic!("an odd number of digits");
    };
    pairs
        .iter()
        .map(|pair| {
            let pair = std::str::from_utf8(pair).expect("ASCII digits");
            u8::from_str_radix(pair, 16).expect("two digits")
        })
        .collect()
}

#[test]
fn one_member_comes_out_of_a_cabinet() {
    let first = "1f4af2c49945ced3c9c075d11dde620e9ce82875fc007e0e2eab81626856c10a";
    let second = "0a6b13a815c0bc1af30866719329e502371f7cae273b25fe2c0a180bc08b4428";
    for (member, size, expected) in [("fil0001", 120, first), ("fil0002", 40_000, second)] {
        let data = Scratch::new("cabinet");
        let kind = Kind::CabinetMember {
            member: member.to_owned(),
            name: "maker.dll".to_owned(),
            size,
            sha256: expected.parse().expect("a SHA-256"),
        };
        let folder = fetch_archive(&data, kind, &cabinet()).expect("unpack the member");
        let names: Vec<String> = tree(&folder).into_keys().collect();
        assert_eq!(names, ["maker.dll"]);
        let content = fs::read(folder.join("maker.dll")).expect("read the member");
        assert_eq!(content.len() as u64, size);
        assert_eq!(sha256(&content).to_string(), expected);
    }
}

#[test]
fn a_member_is_used_only_with_its_own_size_and_sha256() {
    let right = "1f4af2c49945ced3c9c075d11dde620e9ce82875fc007e0e2eab81626856c10a";
    let other = "0a6b13a815c0bc1af30866719329e502371f7cae273b25fe2c0a180bc08b4428";
    for (member, size, expected) in [
        ("fil0001", 119, right),
        ("fil0001", 121, right),
        ("fil0001", 120, other),
        ("fil0003", 120, right),
    ] {
        let data = Scratch::new("member");
        let before = install(&data, "2.0", b"before");
        let kind = Kind::CabinetMember {
            member: member.to_owned(),
            name: "maker.dll".to_owned(),
            size,
            sha256: expected.parse().expect("a SHA-256"),
        };
        let result = fetch_archive(&data, kind, &cabinet());
        let Err(FetchError::Archive { reason, .. }) = result else {
            panic!("{member} {size}: {result:?}");
        };
        match reason {
            ArchiveError::NoMember { member } => assert_eq!(member, "fil0003"),
            ArchiveError::WrongMember { member } => assert_eq!(member, "fil0001"),
            other => panic!("{member} {size}: {other}"),
        }
        assert_eq!(tree(&before), expected_tree(&[("tool.bin", "644 before")]));
    }
}
