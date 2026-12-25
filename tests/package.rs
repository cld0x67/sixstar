//! The scripts that make the files for Linux, on folders made up here.
#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const APP_ID: &str = "io.github.uwuclxdy.sixstar";

fn repository() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// An empty folder that only the test of this name uses.
fn empty_folder(test: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("package")
        .join(test);
    if folder.exists() {
        fs::remove_dir_all(&folder).expect("empty the folder");
    }
    fs::create_dir_all(&folder).expect("make the folder");
    folder
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("make the folder");
    fs::write(path, text).expect("write the file");
}

fn write_program(path: &Path, text: &str) {
    write(path, text);
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("make it a program");
}

/// Runs a command in which `programs` hides the programs of the same name.
fn run(command: &mut Command, programs: &Path) -> (bool, String) {
    let path = env::var_os("PATH").expect("PATH is set");
    let path = env::join_paths(
        [programs.to_owned()]
            .into_iter()
            .chain(env::split_paths(&path)),
    )
    .expect("join PATH");
    let Output { status, stderr, .. } = command
        .env("PATH", path)
        .output()
        .expect("start the script");
    (
        status.success(),
        // The search prints what stands around a find, which may be bytes of a packed file.
        String::from_utf8_lossy(&stderr).into_owned(),
    )
}

/// Copies what the scripts read from the repository, without the program's own source: the files
/// at the top of each folder, the licence files, and the macOS icon set.
fn copy_packaging(to: &Path) {
    let mut folders = vec!["packaging".to_owned(), "packaging/licences".to_owned()];
    for entry in fs::read_dir(repository().join("ui/fonts")).expect("list the fonts") {
        let entry = entry.expect("read the fonts");
        if entry.file_type().expect("the font's type").is_dir() {
            folders.push(format!("ui/fonts/{}", entry.file_name().to_string_lossy()));
        }
    }
    for folder in folders {
        let copy = to.join(&folder);
        fs::create_dir_all(&copy).expect("make the folder");
        for entry in fs::read_dir(repository().join(&folder)).expect("list the folder") {
            let entry = entry.expect("read the folder");
            if entry.file_type().expect("read the entry's type").is_dir() {
                continue;
            }
            fs::copy(entry.path(), copy.join(entry.file_name())).expect("copy the file");
        }
    }
    let icons = to.join("packaging/sixstar.iconset");
    fs::create_dir_all(&icons).expect("make the icon set");
    for entry in
        fs::read_dir(repository().join("packaging/sixstar.iconset")).expect("list the icon set")
    {
        let entry = entry.expect("read the icon set");
        fs::copy(entry.path(), icons.join(entry.file_name())).expect("copy the icon");
    }
    fs::copy(repository().join("about.toml"), to.join("about.toml")).expect("copy about.toml");
}

/// Copies everything the Windows and macOS build scripts read from the repository.
fn copy_inputs(to: &Path) {
    copy_packaging(to);
    fs::copy(repository().join("Cargo.toml"), to.join("Cargo.toml")).expect("copy Cargo.toml");
    fs::copy(repository().join("LICENSE"), to.join("LICENSE")).expect("copy LICENSE");
}

/// A program whose section headers end the file, as a stripped program's do.
const ELF: &str = "/usr/bin/true";

/// Writes an AppImage made of the program `ELF` and `image` after it.
fn write_appimage(path: &Path, image: &[u8]) {
    let mut file = fs::read(ELF).expect("read the ELF");
    file.extend_from_slice(image);
    fs::write(path, file).expect("write the AppImage");
}

/// Searches `path` on a computer named `workshop` whose user is named `user`.
fn search(folder: &Path, user: &str, path: &Path) -> (bool, String) {
    let programs = folder.join("programs");
    write_program(
        &programs.join("id"),
        &format!("#!/bin/sh\ncase $1 in -un) echo {user} ;; *) exec /usr/bin/id \"$@\" ;; esac\n"),
    );
    write_program(&programs.join("uname"), "#!/bin/sh\necho workshop.lan\n");
    // Unpacks "image of a name" found at the offset it is given into a file that names the user,
    // and "image of nothing" into one that does not.
    write_program(
        &programs.join("unsquashfs"),
        "#!/bin/sh\n\
         while [ $# -gt 1 ]; do\n\
           case $1 in -offset) offset=$2; shift ;; -dest) dest=$2; shift ;; esac; shift\n\
         done\n\
         case $(tail -c +$((offset + 1)) \"$1\") in\n\
           'image of a name') who=some ;;\n\
           'image of nothing') who=no ;;\n\
           *) echo \"no image at $offset\" >&2; exit 1 ;;\n\
         esac\n\
         mkdir \"$dest\" && printf '%sbody' $who >\"$dest/file\"\n",
    );
    run(
        Command::new(repository().join("packaging/check-private.sh")).arg(path),
        &programs,
    )
}

/// Width and height of a PNG file, from its header.
fn png_size(path: &Path) -> (u32, u32) {
    let bytes = fs::read(path).expect("read the PNG");
    assert_eq!(
        &bytes[..8],
        b"\x89PNG\r\n\x1a\n",
        "{} is not a PNG",
        path.display()
    );
    let number = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
    (number(16), number(20))
}

/// The value of `key` in a small XML property list, as a string or `true`.
fn plist_value(text: &str, key: &str) -> Option<String> {
    let marker = format!("<key>{key}</key>");
    let after = text.split_once(&marker)?.1.trim_start();
    if let Some(rest) = after.strip_prefix("<string>") {
        Some(rest.split_once("</string>")?.0.to_owned())
    } else {
        after.starts_with("<true/>").then(|| "true".to_owned())
    }
}

/// `text` as UTF-16 little-endian bytes, as a Windows version resource holds its strings.
fn utf16le(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// The SHA-256 of a file, as hex.
fn sha256_file(path: &Path) -> String {
    let output = Command::new("sha256sum")
        .arg(path)
        .output()
        .expect("start sha256sum");
    assert!(output.status.success(), "sha256sum: {output:?}");
    String::from_utf8(output.stdout)
        .expect("a hash")
        .split_whitespace()
        .next()
        .expect("a hash")
        .to_owned()
}

/// Writes a stored zip file with the named files.
fn write_zip<T: AsRef<[u8]>>(path: &Path, entries: &[(&str, T)]) {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in entries {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .expect("start the entry");
        std::io::Write::write_all(&mut writer, content.as_ref()).expect("write the entry");
    }
    let bytes = writer.finish().expect("finish the zip").into_inner();
    fs::write(path, bytes).expect("write the zip");
}

/// Every file of a zip archive by name, with its bytes.
fn zip_entries(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let file = fs::File::open(path).expect("open the zip");
    let mut archive = zip::ZipArchive::new(file).expect("read the zip");
    let mut entries = BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("read an entry");
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).expect("read the entry");
        let name = entry.name().expect("a UTF-8 entry name").into_owned();
        entries.insert(name, bytes);
    }
    entries
}

/// Every entry of a zip archive with its stored date and time, as year, month, day, hour, minute
/// and second.
fn zip_times(path: &Path) -> BTreeMap<String, [u16; 6]> {
    let file = fs::File::open(path).expect("open the zip");
    let mut archive = zip::ZipArchive::new(file).expect("read the zip");
    let mut times = BTreeMap::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).expect("read an entry");
        let time = entry.last_modified().expect("the entry's time");
        times.insert(
            entry.name().expect("a UTF-8 entry name").into_owned(),
            [
                time.year(),
                u16::from(time.month()),
                u16::from(time.day()),
                u16::from(time.hour()),
                u16::from(time.minute()),
                u16::from(time.second()),
            ],
        );
    }
    times
}

/// Writes an `ar` archive with one member `member` holding `content`, as GNU ar lays it out.
fn write_ar(path: &Path, member: &str, content: &[u8]) {
    let mut archive = b"!<arch>\n".to_vec();
    let mut header = [b' '; 60];
    let mut put = |at: usize, width: usize, text: &str| {
        let bytes = text.as_bytes();
        assert!(bytes.len() <= width, "{text} does not fit in {width} bytes");
        header[at..at + bytes.len()].copy_from_slice(bytes);
    };
    put(0, 16, &format!("{member}/"));
    put(16, 12, "0");
    put(28, 6, "0");
    put(34, 6, "0");
    put(40, 8, "100644");
    put(48, 10, &content.len().to_string());
    header[58..60].copy_from_slice(b"`\n");
    archive.extend_from_slice(&header);
    archive.extend_from_slice(content);
    if content.len() % 2 == 1 {
        archive.push(b'\n');
    }
    fs::write(path, archive).expect("write the ar archive");
}

/// The gzip bytes of `text`, with no name or time in the header.
fn gzip_of(folder: &Path, name: &str, text: &str) -> Vec<u8> {
    let plain = folder.join(name);
    write(&plain, text);
    let status = Command::new("gzip")
        .arg("-n")
        .arg(&plain)
        .status()
        .expect("start gzip");
    assert!(status.success(), "{status}");
    fs::read(folder.join(format!("{name}.gz"))).expect("read the gzip file")
}

/// Writes a stand-in program with `@ROOT@` replaced by the tree it runs for.
fn stub_program(path: &Path, text: &str, root: &Path) {
    write_program(path, &text.replace("@ROOT@", &root.display().to_string()));
}

/// Resolves a program name on this machine's PATH.
fn system_program(name: &str) -> PathBuf {
    for folder in env::split_paths(&env::var_os("PATH").expect("PATH is set")) {
        let path = folder.join(name);
        if path.is_file() {
            return path;
        }
    }
    panic!("no {name} on PATH");
}

/// Runs a command with `path` as its whole PATH.
fn run_with_path(command: &mut Command, path: &Path) -> (bool, String) {
    let Output { status, stderr, .. } = command
        .env("PATH", path)
        .output()
        .expect("start the script");
    (
        status.success(),
        // The search prints what stands around a find, which may be bytes of a packed file.
        String::from_utf8_lossy(&stderr).into_owned(),
    )
}

/// Makes the folders of `crates`, each named `name-version`, as cargo unpacks them, and gives the
/// part of `cargo metadata` that says where they lie.
fn crate_folders(root: &Path, crates: &[&str]) -> String {
    let registry = root.join("registry");
    let packages: Vec<String> = crates
        .iter()
        .map(|name| {
            let folder = registry.join(name);
            write(&folder.join("src/lib.rs"), "");
            format!("{{\"manifest_path\":\"{}/Cargo.toml\"}}", folder.display())
        })
        .collect();
    format!("\"packages\":[{}]", packages.join(","))
}

/// A stand-in for the Windows build: the inputs it reads, fake system libraries, and programs
/// that answer as cargo, rustc, objdump, wrestool, curl and git do.
struct WindowsStand {
    root: PathBuf,
    programs: PathBuf,
}

/// Where the stand-in for the Windows compiler has the licence of the runtime it links in.
const MINGW_TEXT: &str = "mingw/share/licenses/mingw-w64-crt/COPYING.MinGW-w64-runtime.txt";

fn windows_stand(test: &str) -> WindowsStand {
    let root = empty_folder(test);
    copy_inputs(&root);
    let programs = root.join("programs");
    let fixtures = root.join("fixtures");
    fs::create_dir_all(&programs).expect("make programs");
    fs::create_dir_all(&fixtures).expect("make fixtures");

    let sysroot = root.join("sysroot");
    write(
        &fixtures.join("packages"),
        &crate_folders(&root, &["slint-1.19.1"]),
    );
    let libdir = sysroot.join("lib/rustlib/x86_64-pc-windows-gnu/lib");
    write(&libdir.join("libstd-test.rlib"), "stub std");
    write(
        &sysroot.join("share/doc/rust/COPYRIGHT-library.html"),
        "Rust standard library licences",
    );

    let about = root.join("about/cargo-about-0.9.3-stub");
    write_program(
        &about.join("cargo-about"),
        "#!/bin/sh\n\
         out=\n\
         while [ $# -gt 0 ]; do\n\
           case $1 in --output-file) out=$2; shift 2 ;; *) shift ;; esac\n\
         done\n\
         printf '%s\\n' '- slint 1.19.1, GPL-3.0-only' '- zip 9.9.0, MIT' >\"$out\"\n",
    );
    let tarball = fixtures.join("cargo-about.tar.gz");
    let tar = Command::new("tar")
        .args(["-czf"])
        .arg(&tarball)
        .args(["-C"])
        .arg(root.join("about"))
        .arg("cargo-about-0.9.3-stub")
        .status()
        .expect("start tar");
    assert!(tar.success(), "{tar}");
    write(
        &root.join("packaging/downloads.txt"),
        &format!(
            "# test downloads\n{} cargo-about.tar.gz https://example.invalid/cargo-about.tar.gz\n",
            sha256_file(&tarball)
        ),
    );

    stub_program(
        &programs.join("cargo"),
        "#!/bin/sh\n\
         if [ \"$1\" = metadata ]; then\n\
           printf '{\"target_directory\":\"%s\",\"build_directory\":\"/fake-build/xyz\",%s}\\n' \"${CARGO_TARGET_DIR:-@ROOT@/target}\" \"$(cat \"@ROOT@/fixtures/packages\")\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = tree ]; then\n\
           printf '%s\\n' '0 sixstar v0.1.0 (/sixstar)' '1 slint v1.19.1'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = build ]; then\n\
           printf '%s\\n' \"$*\" >> \"@ROOT@/fixtures/cargo.log\"\n\
           printf 'CFLAGS=%s\\n' \"${CFLAGS:-}\" >> \"@ROOT@/fixtures/cargo.log\"\n\
           shift\n\
           target=\n\
           config=\n\
           while [ $# -gt 0 ]; do\n\
             case $1 in --target) target=$2; shift 2 ;; --config) config=$2; shift 2 ;; *) shift ;; esac\n\
           done\n\
           [ -z \"$config\" ] || cat \"$config\" >> \"@ROOT@/fixtures/cargo.log\"\n\
           mkdir -p \"$CARGO_TARGET_DIR/$target/release\"\n\
           printf 'stub windows program\\n' > \"$CARGO_TARGET_DIR/$target/release/sixstar.exe\"\n\
           exit 0\n\
         fi\n\
         echo \"cargo stub: $*\" >&2\n\
         exit 1\n",
        &root,
    );
    stub_program(
        &programs.join("rustc"),
        "#!/bin/sh\n\
         case \"$*\" in\n\
           *\"--print sysroot\"*) echo \"@ROOT@/sysroot\" ;;\n\
           *\"-vV\"*) printf '%s\\n' 'rustc 1.100.1' 'commit-hash: 0123456789abcdef0123456789abcdef01234567' ;;\n\
           *\"--print target-libdir\"*) echo \"@ROOT@/sysroot/lib/rustlib/x86_64-pc-windows-gnu/lib\" ;;\n\
           *) echo \"rustc stub: $*\" >&2; exit 1 ;;\n\
         esac\n",
        &root,
    );
    stub_program(
        &programs.join("x86_64-w64-mingw32-objdump"),
        "#!/bin/sh\ncat \"@ROOT@/fixtures/pe.txt\"\n",
        &root,
    );
    stub_program(
        &programs.join("wrestool"),
        "#!/bin/sh\n\
         case \" $* \" in\n\
           *\" -l \"*) cat \"@ROOT@/fixtures/resources.txt\" ;;\n\
           *\"--type=16\"*) cat \"@ROOT@/fixtures/version-resource.bin\" ;;\n\
           *\"--type=24\"*) cat \"@ROOT@/fixtures/manifest-resource.txt\" ;;\n\
           *) echo \"wrestool stub: $*\" >&2; exit 1 ;;\n\
         esac\n",
        &root,
    );
    stub_program(
        &programs.join("curl"),
        "#!/bin/sh\n\
         out=\n\
         while [ $# -gt 0 ]; do\n\
           case $1 in -o) out=$2; shift 2 ;; *) shift ;; esac\n\
         done\n\
         cp \"@ROOT@/fixtures/cargo-about.tar.gz\" \"$out\"\n",
        &root,
    );
    stub_program(
        &programs.join("git"),
        "#!/bin/sh\n\
         case \"$*\" in\n\
           'rev-parse HEAD') echo 0123456789abcdef0123456789abcdef01234567 ;;\n\
           'status --porcelain') : ;;\n\
           'log -1 --format=%ct') echo 1700000000 ;;\n\
           *) exit 1 ;;\n\
         esac\n",
        &root,
    );
    for tool in ["x86_64-w64-mingw32-ar", "x86_64-w64-mingw32-windres"] {
        write_program(&programs.join(tool), "#!/bin/sh\nexit 0\n");
    }
    stub_program(
        &programs.join("x86_64-w64-mingw32-gcc"),
        "#!/bin/sh\n\
         [ \"$*\" != -print-file-name=crt2.o ] || echo \"@ROOT@/mingw/x86_64-w64-mingw32/lib/crt2.o\"\n",
        &root,
    );
    write(&root.join("mingw/x86_64-w64-mingw32/lib/crt2.o"), "");
    write(
        &root.join(MINGW_TEXT),
        "Copyright (c) 2009 by the mingw-w64 project\n",
    );

    let manifest = fs::read_to_string(repository().join("packaging/sixstar.exe.manifest"))
        .expect("read the manifest");
    write_windows_fixtures(&root, "ok", &manifest);
    WindowsStand { root, programs }
}

/// Writes the Windows check fixtures for `case`: the healthy program for `ok`, or one property
/// broken.
fn write_windows_fixtures(root: &Path, case: &str, manifest: &str) {
    let fixtures = root.join("fixtures");
    let version = env!("CARGO_PKG_VERSION");
    let pe = match case {
        "console" => "Subsystem\t\t00000003\t(Windows CUI)\n\tDLL Name: KERNEL32.dll\n".to_owned(),
        "runtime" => "Subsystem\t\t00000002\t(Windows GUI)\n\tDLL Name: KERNEL32.dll\n\tDLL Name: libgcc_s_seh-1.dll\n"
            .to_owned(),
        _ => "Subsystem\t\t00000002\t(Windows GUI)\n\tDLL Name: KERNEL32.dll\n\tDLL Name: api-ms-win-crt-runtime-l1-1-0.dll\n\tDLL Name: combase.dll\n"
            .to_owned(),
    };
    write(&fixtures.join("pe.txt"), &pe);
    let icons = if case == "icons" { 5 } else { 6 };
    let mut resources = String::new();
    for index in 1..=icons {
        writeln!(
            resources,
            "--type=3 --name={index} --language=1033 [type=icon offset=0x0 size=1]"
        )
        .expect("write the resource list");
    }
    resources.push_str(
        "--type=14 --name=1 --language=1033 [type=group_icon offset=0x0 size=90]\n\
         --type=16 --name=1 --language=1033 [type=version offset=0x0 size=400]\n\
         --type=24 --name=1 --language=1033 [offset=0x0 size=900]\n",
    );
    write(&fixtures.join("resources.txt"), &resources);
    let version_text = if case == "version" {
        format!("FileVersion\0{version}.9\0ProductVersion\0{version}.9\0")
    } else {
        format!("FileVersion\0{version}\0ProductVersion\0{version}\0")
    };
    fs::write(
        fixtures.join("version-resource.bin"),
        utf16le(&version_text),
    )
    .expect("write the version fixture");
    let written = if case == "manifest" {
        manifest.replace("level=\"asInvoker\"", "level=\"highestAvailable\"")
    } else {
        manifest.to_owned()
    };
    write(&fixtures.join("manifest-resource.txt"), &written);
}

/// A stand-in for the macOS build: the inputs it reads, fake system libraries, and programs that
/// answer as cargo, rustc, lipo, iconutil, codesign, ditto, plutil, curl, git and uname do.
struct MacStand {
    root: PathBuf,
    programs: PathBuf,
}

fn macos_stand(test: &str) -> MacStand {
    let root = empty_folder(test);
    copy_inputs(&root);
    let programs = root.join("programs");
    let fixtures = root.join("fixtures");
    fs::create_dir_all(&programs).expect("make programs");
    fs::create_dir_all(&fixtures).expect("make fixtures");

    let sysroot = root.join("sysroot");
    write(
        &fixtures.join("packages"),
        &crate_folders(&root, &["slint-1.19.1", "zbus-5.19.0"]),
    );
    for target in ["aarch64-apple-darwin", "x86_64-apple-darwin"] {
        write(
            &sysroot.join(format!("lib/rustlib/{target}/lib/libstd-test.rlib")),
            "stub std",
        );
    }
    write(
        &sysroot.join("share/doc/rust/COPYRIGHT-library.html"),
        "Rust standard library licences",
    );

    let about = root.join("about/cargo-about-stub");
    write_program(
        &about.join("cargo-about"),
        "#!/bin/sh\n\
         out=\n\
         while [ $# -gt 0 ]; do\n\
           case $1 in --output-file) out=$2; shift 2 ;; *) shift ;; esac\n\
         done\n\
         printf '%s\\n' '- slint 1.19.1, GPL-3.0-only' '- zbus 5.19.0, MIT' >\"$out\"\n",
    );
    let tarball = fixtures.join("cargo-about-macos.tar.gz");
    let tar = Command::new("tar")
        .args(["-czf"])
        .arg(&tarball)
        .args(["-C"])
        .arg(root.join("about"))
        .arg("cargo-about-stub")
        .status()
        .expect("start tar");
    assert!(tar.success(), "{tar}");
    write(
        &root.join("packaging/downloads.txt"),
        &format!(
            "# test downloads\n{} cargo-about-macos.tar.gz https://example.invalid/cargo-about-macos.tar.gz\n",
            sha256_file(&tarball)
        ),
    );
    write(&fixtures.join("archs.txt"), "x86_64 arm64");
    write(&fixtures.join("codesign.log"), "");

    let version = env!("CARGO_PKG_VERSION");
    stub_program(
        &programs.join("uname"),
        "#!/bin/sh\n\
         case $1 in\n\
           -sm) echo 'Darwin arm64' ;;\n\
           -n) echo workshop.lan ;;\n\
           *) echo \"uname stub: $*\" >&2; exit 1 ;;\n\
         esac\n",
        &root,
    );
    stub_program(
        &programs.join("cargo"),
        "#!/bin/sh\n\
         if [ \"$1\" = metadata ]; then\n\
           printf '{\"target_directory\":\"%s\",\"build_directory\":\"/fake-build/xyz\",%s}\\n' \"${CARGO_TARGET_DIR:-@ROOT@/target}\" \"$(cat \"@ROOT@/fixtures/packages\")\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = tree ]; then\n\
           printf '%s\\n' '0 sixstar v0.1.0 (/sixstar)' '1 slint v1.19.1' '1 zbus v5.19.0'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = build ]; then\n\
           printf '%s\\n' \"$*\" >> \"@ROOT@/fixtures/cargo.log\"\n\
           printf 'ENCODED=%s\\n' \"${CARGO_ENCODED_RUSTFLAGS:-}\" >> \"@ROOT@/fixtures/cargo.log\"\n\
           printf 'CFLAGS=%s\\n' \"${CFLAGS:-}\" >> \"@ROOT@/fixtures/cargo.log\"\n\
           shift\n\
           target=\n\
           binary=sixstar\n\
           while [ $# -gt 0 ]; do\n\
             case $1 in --target) target=$2; shift 2 ;; --bin) binary=$2; shift 2 ;; *) shift ;; esac\n\
           done\n\
           mkdir -p \"$CARGO_TARGET_DIR/$target/release\"\n\
           printf 'slice %s\\n' \"$target\" > \"$CARGO_TARGET_DIR/$target/release/$binary\"\n\
           exit 0\n\
         fi\n\
         echo \"cargo stub: $*\" >&2\n\
         exit 1\n",
        &root,
    );
    stub_program(
        &programs.join("rustc"),
        "#!/bin/sh\n\
         case \"$*\" in\n\
           *\"--print sysroot\"*) echo \"@ROOT@/sysroot\" ;;\n\
           *\"-vV\"*) printf '%s\\n' 'rustc 1.100.1' 'commit-hash: 0123456789abcdef0123456789abcdef01234567' ;;\n\
           *\"--print target-libdir\"*)\n\
             target=\n\
             previous=\n\
             for argument in \"$@\"; do\n\
               [ \"$previous\" != --target ] || target=$argument\n\
               previous=$argument\n\
             done\n\
             echo \"@ROOT@/sysroot/lib/rustlib/$target/lib\" ;;\n\
           *) echo \"rustc stub: $*\" >&2; exit 1 ;;\n\
         esac\n",
        &root,
    );
    stub_program(
        &programs.join("lipo"),
        &format!(
            "#!/bin/sh\n\
             case $1 in\n\
               -create)\n\
                 shift\n\
                 out=\n\
                 while [ $# -gt 0 ]; do\n\
                   case $1 in -output) out=$2; shift 2 ;; *) shift ;; esac\n\
                 done\n\
                 printf '#!/bin/sh\\necho \"sixstar {version}\"\\n' > \"$out\"\n\
                 chmod +x \"$out\" ;;\n\
               -archs) cat \"@ROOT@/fixtures/archs.txt\" ;;\n\
               *) exit 1 ;;\n\
             esac\n"
        ),
        &root,
    );
    stub_program(
        &programs.join("iconutil"),
        "#!/bin/sh\n\
         out=\n\
         while [ $# -gt 0 ]; do\n\
           case $1 in -o) out=$2; shift 2 ;; *) shift ;; esac\n\
         done\n\
         mkdir -p \"$(dirname \"$out\")\"\n\
         printf 'icns stub\\n' > \"$out\"\n",
        &root,
    );
    stub_program(
        &programs.join("codesign"),
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"@ROOT@/fixtures/codesign.log\"\n",
        &root,
    );
    stub_program(
        &programs.join("ditto"),
        "#!/bin/sh\n\
         while [ $# -gt 2 ]; do shift; done\n\
         exec zip -qr \"$2\" \"$1\"\n",
        &root,
    );
    stub_program(
        &programs.join("plutil"),
        "#!/bin/sh\n\
         case $1 in\n\
           -lint) exit 0 ;;\n\
           -extract)\n\
             value=$(awk -v key=\"$2\" '\n\
               index($0, \"<key>\" key \"</key>\") { wanted = 1; next }\n\
               wanted && /<string>/ { text = $0; sub(/.*<string>/, \"\", text); sub(/<\\/string>.*/, \"\", text); print text; exit }\n\
               wanted && /<true\\/>/ { print \"true\"; exit }\n\
             ' \"$4\")\n\
             [ -n \"$value\" ] || exit 1\n\
             printf '%s\\n' \"$value\" ;;\n\
           *) exit 1 ;;\n\
         esac\n",
        &root,
    );
    stub_program(
        &programs.join("curl"),
        "#!/bin/sh\n\
         out=\n\
         while [ $# -gt 0 ]; do\n\
           case $1 in -o) out=$2; shift 2 ;; *) shift ;; esac\n\
         done\n\
         cp \"@ROOT@/fixtures/cargo-about-macos.tar.gz\" \"$out\"\n",
        &root,
    );
    stub_program(
        &programs.join("git"),
        "#!/bin/sh\n\
         case \"$*\" in\n\
           'rev-parse HEAD') echo 0123456789abcdef0123456789abcdef01234567 ;;\n\
           'status --porcelain') : ;;\n\
           *) exit 1 ;;\n\
         esac\n",
        &root,
    );
    stub_program(&programs.join("cc"), "#!/bin/sh\nexit 0\n", &root);
    stub_program(
        &programs.join("shasum"),
        "#!/bin/sh\nshift 2\nsha256sum \"$1\"\n",
        &root,
    );
    MacStand { root, programs }
}

#[test]
fn file_that_names_nobody_passes() {
    let folder = empty_folder("names-nobody");
    let file = folder.join("file");
    write(&file, "/cargo/registry/src/lib.rs /home /tmp sixstar");
    assert_eq!(search(&folder, "somebody", &file), (true, String::new()));
}

#[test]
fn file_that_names_this_computer_is_refused() {
    let folder = empty_folder("names-computer");
    let home = env::var("HOME").expect("HOME is set");
    let cargo = env::var("CARGO_HOME").unwrap_or_else(|_| format!("{home}/.cargo"));
    for (name, text) in [
        ("home", format!("{home}/notes")),
        ("cargo", format!("{cargo}/registry/src/lib.rs")),
        (
            "source",
            format!("{}/src/main.rs", env!("CARGO_MANIFEST_DIR")),
        ),
        ("user", "made by somebody".to_owned()),
        ("user-in-capitals", "MADE BY SOMEBODY".to_owned()),
        ("host", "made on workshop".to_owned()),
        ("between-binary", "\0\u{1}\u{7f}somebody\0\u{2}".to_owned()),
    ] {
        let file = folder.join(name);
        write(&file, &text);
        let (passed, message) = search(&folder, "somebody", &file);
        assert!(!passed, "{name} passed");
        assert!(message.contains("tells who built it"), "{name}: {message}");
    }
}

#[test]
fn public_name_of_the_program_passes_though_the_user_has_it_too() {
    let account = APP_ID.split('.').nth(2).expect("the account");
    let folder = empty_folder("public-name");
    let file = folder.join("file");
    write(
        &file,
        &format!(
            "{APP_ID} /{} https://github.com/{account}/sixstar \
             https://api.github.com/repos/{account}/sixstar",
            APP_ID.replace('.', "/")
        ),
    );
    assert_eq!(search(&folder, account, &file), (true, String::new()));

    for text in [
        format!("{APP_ID} by {account}"),
        format!("/srv/{account}/sixstar"),
        format!("https://github.com/{account}/another"),
    ] {
        write(&file, &text);
        assert!(!search(&folder, account, &file).0, "{text}");
    }
}

#[test]
fn search_reaches_names_links_and_packed_files() {
    let folder = empty_folder("packed");

    let names = folder.join("names");
    write(&names.join("deep/of-somebody"), "");
    let links = folder.join("links");
    fs::create_dir_all(&links).expect("make the folder");
    symlink("/srv/somebody", links.join("link")).expect("make the link");
    let deep = folder.join("deep");
    write(&deep.join("a/b/file"), "somebody");

    write(&folder.join("plain/file"), "nothing");
    let pack = |name: &str, owner: &str, content: &str| {
        let archive = folder.join(name);
        let status = Command::new("tar")
            .args(["--create", "--gzip", "--owner", owner, "--group=nobody:0"])
            .arg("--file")
            .arg(&archive)
            .arg("--directory")
            .args([&folder, Path::new(content)])
            .status()
            .expect("start tar");
        assert!(status.success(), "{status}");
        archive
    };
    let owner = pack("owner.tar.gz", "somebody:0", "plain");
    let content = pack("content.tar.gz", "nobody:0", "deep");

    let image = folder.join("image.AppImage");
    write_appimage(&image, b"image of a name");

    for path in [&names, &links, &deep, &owner, &content, &image] {
        let (passed, message) = search(&folder, "somebody", path);
        assert!(!passed, "{} passed", path.display());
        assert!(message.contains("tells who built it"), "{message}");
    }

    let neutral = pack("neutral.tar.gz", "nobody:0", "plain");
    assert_eq!(search(&folder, "somebody", &neutral), (true, String::new()));
}

/// Every place in which `packed_folder` names the user, as the search names it: files beside
/// archives, and archives beside each other and in each other.
const PLACES: [&str; 12] = [
    "outer/a.AppImage, unpacked/file",
    "outer/b.txt",
    "outer/c.zip, unpacked/inner.zip, unpacked/deep/file",
    // A name of a file in there.
    "outer/c.zip, unpacked/inner.zip, unpacked",
    "outer/c.zip, unpacked/last.txt",
    "outer/d.zip, unpacked/file",
    "outer/e.tar.gz, unpacked, unpacked/content/a.AppImage, unpacked/file",
    "outer/e.tar.gz, unpacked, unpacked/content/last.txt",
    // A zip under another name.
    "outer/f.bin, unpacked/file",
    "outer/g.gz, unpacked",
    // UTF-16, as Windows programs hold their text.
    "outer/h.exe",
    "outer/i.txt",
];

/// Writes the folder of `PLACES`, all of them made by `maker`.
fn packed_folder(folder: &Path, maker: &str) -> PathBuf {
    let text = format!("made by {maker}");
    let image: &[u8] = if maker == "somebody" {
        b"image of a name"
    } else {
        b"image of nothing"
    };
    let outer = folder.join("outer");
    let content = folder.join("content");
    for made in [&outer, &content] {
        if made.exists() {
            fs::remove_dir_all(made).expect("empty the folder");
        }
        fs::create_dir_all(made).expect("make the folder");
    }
    let run = |command: &mut Command| {
        let status = command.status().expect("start the packer");
        assert!(status.success(), "{status}");
    };

    write_appimage(&outer.join("a.AppImage"), image);
    write(&outer.join("b.txt"), &text);
    let inner = folder.join("inner.zip");
    write_zip(
        &inner,
        &[("deep/file", text.as_str()), (&format!("of-{maker}"), "")],
    );
    let inner = fs::read(&inner).expect("read the zip");
    write_zip(
        &outer.join("c.zip"),
        &[
            ("inner.zip", inner.as_slice()),
            ("last.txt", text.as_bytes()),
        ],
    );
    write_zip(&outer.join("d.zip"), &[("file", &text)]);
    write_appimage(&content.join("a.AppImage"), image);
    write(&content.join("last.txt"), &text);
    run(Command::new("tar")
        .args(["--create", "--gzip", "--owner=nobody:0", "--group=nobody:0"])
        .arg("--file")
        .arg(outer.join("e.tar.gz"))
        .arg("--directory")
        .args([folder, Path::new("content")]));
    write_zip(&outer.join("f.bin"), &[("file", &text)]);
    write(&outer.join("g"), &text);
    run(Command::new("gzip").arg(outer.join("g")));
    fs::write(outer.join("h.exe"), utf16le(&text)).expect("write the program");
    write(&outer.join("i.txt"), &text);
    outer
}

/// Protects whoever builds a package: one name that slips through is public for good.
/// Takes some seconds, because every file in every archive is unpacked and searched by itself.
#[test]
fn search_reaches_every_place_beside_and_inside_archives() {
    let folder = empty_folder("archives");
    let outer = packed_folder(&folder, "nobody");
    assert_eq!(search(&folder, "somebody", &outer), (true, String::new()));

    packed_folder(&folder, "somebody");
    let (passed, message) = search(&folder, "somebody", &outer);
    assert!(!passed, "{message}");
    for place in PLACES {
        let said = format!("{place} tells who built it:");
        assert!(
            message.lines().any(|line| line.ends_with(&said)),
            "{place}: {message}"
        );
    }

    let own_name = folder.join("of-somebody.txt");
    write(&own_name, "");
    let (passed, message) = search(&folder, "somebody", &own_name);
    assert!(!passed && message.contains("the name of "), "{message}");
}

#[test]
fn search_that_cannot_run_does_not_pass() {
    let folder = empty_folder("cannot-run");
    assert!(!search(&folder, "somebody", &folder.join("missing")).0);

    let broken = folder.join("broken.tar.gz");
    write(&broken, "no archive");
    assert!(!search(&folder, "somebody", &broken).0);

    let broken = folder.join("broken.zip");
    write(&broken, "no archive");
    let (passed, message) = search(&folder, "somebody", &broken);
    assert!(!passed && message.contains("cannot unpack"), "{message}");

    let unknown = folder.join("unknown");
    fs::write(&unknown, b"\xfd7zXZ\0").expect("write the archive");
    let (passed, message) = search(&folder, "somebody", &unknown);
    assert!(!passed && message.contains("cannot unpack"), "{message}");

    let broken = folder.join("broken.AppImage");
    write_program(&broken, "#!/bin/sh\n");
    let (passed, message) = search(&folder, "somebody", &broken);
    assert!(!passed && message.contains("cannot unpack"), "{message}");

    write_appimage(&broken, b"something else");
    let (passed, message) = search(&folder, "somebody", &broken);
    let start = fs::metadata(ELF).expect("the ELF").len();
    assert!(
        !passed && message.contains(&format!("no image at {start}")),
        "{message}"
    );

    // ELF64: the section headers' place at 0x28, their size at 0x3a and their number at 0x3c.
    let elf = fs::read(ELF).expect("read the ELF");
    let field = |at: usize, size: usize| -> usize {
        let mut bytes = [0; 8];
        bytes[..size].copy_from_slice(&elf[at..at + size]);
        usize::try_from(u64::from_le_bytes(bytes)).expect("a number")
    };
    let last = field(0x28, 8) + field(0x3a, 2) * (field(0x3c, 2) - 1);
    let mut without_headers = elf.clone();
    without_headers[0x3c..0x3e].fill(0);
    // The size of the last section, at 0x20 of its header, now reaches past the section headers.
    let mut long_last_section = elf.clone();
    let size = u64::try_from(elf.len()).expect("a size");
    long_last_section[last + 0x20..last + 0x28].copy_from_slice(&size.to_le_bytes());
    for (elf, said) in [
        (
            without_headers,
            "has no section headers that say where its image starts",
        ),
        (
            long_last_section,
            "AppImage tools would look for the image of",
        ),
    ] {
        let mut file = elf;
        file.extend_from_slice(b"image of a name");
        fs::write(&broken, file).expect("write the AppImage");
        let (passed, message) = search(&folder, "somebody", &broken);
        assert!(!passed && message.contains(said), "{message}");
    }
}

/// Protects whoever builds a package: archives of kinds the search cannot open and folders with
/// nothing to search stop it, while an archive holding an empty folder still passes.
#[test]
fn search_refuses_archives_it_cannot_open_and_empty_folders() {
    let folder = empty_folder("cannot-search");
    // An lzma stream of "made by somebody", so its text is found only by decompressing it.
    let lzma = folder.join("stream.bin");
    fs::write(
        &lzma,
        [
            0x5d, 0x00, 0x00, 0x80, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00,
            0x36, 0x98, 0x48, 0xbe, 0x4b, 0x99, 0x40, 0x4f, 0x15, 0xd2, 0x37, 0x9d, 0x56, 0xc4,
            0xa5, 0x22, 0x31, 0xfd, 0xf2, 0x87, 0xff, 0xff, 0xb0, 0xa4, 0x00, 0x00,
        ],
    )
    .expect("write the lzma file");
    let gz = gzip_of(&folder, "member", "made by somebody");
    let deb = folder.join("package.deb");
    write_ar(&deb, "data.tar.gz", &gz);
    let ar = folder.join("members.a");
    write_ar(&ar, "member.gz", &gz);

    for (kind, path) in [("lzma", &lzma), ("deb", &deb), ("ar", &ar)] {
        let (passed, message) = search(&folder, "somebody", path);
        assert!(!passed, "{kind} passed");
        assert!(
            message.contains("cannot unpack") && message.contains("no program"),
            "{kind}: {message}"
        );
    }

    // A folder given on the command line must hold something to search; a pipe cannot be read.
    let empty = folder.join("empty");
    fs::create_dir_all(&empty).expect("make the empty folder");
    let (passed, message) = search(&folder, "somebody", &empty);
    assert!(!passed && message.contains("is empty"), "{message}");

    let pipes = folder.join("only-a-pipe");
    fs::create_dir_all(&pipes).expect("make the folder");
    let status = Command::new("mkfifo")
        .arg(pipes.join("channel"))
        .status()
        .expect("start mkfifo");
    assert!(status.success(), "{status}");
    let (passed, message) = search(&folder, "somebody", &pipes);
    assert!(!passed && message.contains("channel"), "{message}");

    // An archive that holds an empty folder is still searched, and passes when it names nobody.
    let content = folder.join("clean-content");
    fs::create_dir_all(content.join("empty-folder")).expect("make the empty folder");
    let clean = folder.join("clean.tar.gz");
    let status = Command::new("tar")
        .args(["--create", "--gzip", "--owner=nobody:0", "--group=nobody:0"])
        .arg("--file")
        .arg(&clean)
        .arg("--directory")
        .arg(&content)
        .arg("empty-folder")
        .status()
        .expect("start tar");
    assert!(status.success(), "{status}");
    assert_eq!(search(&folder, "somebody", &clean), (true, String::new()));
}

#[test]
fn download_with_another_hash_is_never_used() {
    let folder = empty_folder("another-hash");
    copy_packaging(&folder);
    let programs = folder.join("programs");
    write_program(&programs.join("desktop-file-validate"), "#!/bin/sh\n");
    write_program(
        &programs.join("git"),
        &format!("#!/bin/sh\necho {NOTICE_COMMIT}\n"),
    );
    // Stands in for a server that hands out something else.
    write_program(
        &programs.join("curl"),
        "#!/bin/sh\nwhile [ \"$1\" != -o ]; do shift; done\necho something else >\"$2\"\n",
    );
    let (passed, message) = run(
        &mut Command::new(folder.join("packaging/build-linux.sh")),
        &programs,
    );
    assert!(!passed, "{message}");
    assert!(
        message.contains("is not the file that packaging/downloads.txt names"),
        "{message}"
    );
    let tools = folder.join("target/package/tools");
    let left: Vec<_> = fs::read_dir(&tools)
        .expect("list the tools")
        .map(|entry| entry.expect("read the folder").file_name())
        .collect();
    assert_eq!(left, ["zig.tar.xz.part"], "a file that nothing uses");
    assert!(!folder.join("target/package/release").exists());
    assert!(!folder.join("target/package/lock").exists());
}

/// Writes the notice of the repository in `root`, with `cargo_about` as the program that lists
/// the crates.
fn write_notice(folder: &Path, root: &Path, cargo_about: &Path) -> (bool, String) {
    run(
        Command::new(root.join("packaging/notices.sh"))
            .arg(folder.join("notice"))
            .arg(cargo_about)
            .arg("0123456789abcdef0123456789abcdef01234567"),
        folder,
    )
}

/// Writes in `folder` a crate named `sixstar` that uses the crate `bare` in the folder of that name.
fn crate_with_a_local_dependency(folder: &Path, licence: &str) {
    write(
        &folder.join("Cargo.toml"),
        "[package]\nname = \"sixstar\"\nversion = \"0.1.0\"\nlicense = \"GPL-3.0-only\"\n\
         [dependencies]\nbare = { path = \"bare\" }\n[workspace]\n",
    );
    write(&folder.join("src/lib.rs"), "");
    write(
        &folder.join("bare/Cargo.toml"),
        &format!("[package]\nname = \"bare\"\nversion = \"0.1.0\"\n{licence}"),
    );
    write(&folder.join("bare/src/lib.rs"), "");
    let locked = Command::new(env!("CARGO"))
        .args(["generate-lockfile", "--offline", "--manifest-path"])
        .arg(folder.join("Cargo.toml"))
        .status()
        .expect("start cargo");
    assert!(locked.success(), "{locked}");
}

#[test]
fn font_without_a_licence_stops_the_notice() {
    let folder = empty_folder("font");
    copy_packaging(&folder);
    let font = folder.join("ui/fonts/bare/Bare.ttf");
    write(&font, "");
    assert_eq!(
        write_notice(&folder, &folder, Path::new("/bin/false")),
        (
            false,
            "notices: no licence beside the fonts in ui/fonts/bare\n".to_owned()
        )
    );
    assert!(!folder.join("notice").exists());
}

#[test]
fn crate_missing_from_the_notice_stops_it() {
    let folder = empty_folder("crate");
    let cargo_about = folder.join("cargo-about");
    write_program(
        &cargo_about,
        "#!/bin/sh\nwhile [ \"$1\" != --output-file ]; do shift; done\n\
         echo '- slint 1.19.1, GPL-3.0-only' >\"$2\"\n",
    );
    let (passed, message) = write_notice(&folder, repository(), &cargo_about);
    assert!(!passed);
    assert!(
        message.starts_with("notices: not in the notice: ") && message.contains(" clap v"),
        "{message}"
    );
    assert!(!folder.join("notice").exists());
}

#[test]
#[ignore = "needs the tools that packaging/build-linux.sh downloads"]
fn crate_without_a_licence_stops_the_notice() {
    let folder = empty_folder("unlicensed");
    copy_packaging(&folder);
    crate_with_a_local_dependency(&folder, "");

    let cargo_about = repository().join("target/package/tools/cargo-about/cargo-about");
    let (passed, message) = write_notice(&folder, &folder, &cargo_about);
    assert!(!passed);
    assert!(message.contains("bare"), "{message}");
    assert!(!folder.join("notice").exists());
}

#[test]
fn crate_from_elsewhere_than_crates_io_stops_the_notice() {
    let folder = empty_folder("elsewhere");
    copy_packaging(&folder);
    crate_with_a_local_dependency(&folder, "license = \"MIT\"\n");
    let cargo_about = folder.join("cargo-about");
    write_program(
        &cargo_about,
        "#!/bin/sh\nwhile [ \"$1\" != --output-file ]; do shift; done\n\
         printf '%s\\n' '- bare 0.1.0, MIT' '- slint 1.19.1, GPL-3.0-only' >\"$2\"\n",
    );
    let (passed, message) = write_notice(&folder, &folder, &cargo_about);
    assert!(!passed);
    // Above it cargo may say that it waits for a lock.
    assert_eq!(
        message.lines().last(),
        Some(
            "notices: not from crates.io, so the notice cannot say where its source lies: \
             bare v0.1.0"
        ),
        "{message}"
    );
    assert!(!folder.join("notice").exists());
}

#[test]
fn notice_names_the_repository_at_the_commit() {
    let folder = empty_folder("source");
    copy_packaging(&folder);
    // Stands in for cargo's list of what the program compiles in: Slint alone.
    write_program(
        &folder.join("cargo"),
        &format!(
            "#!/bin/sh\n[ \"$1\" != metadata ] || {{ echo '{{{}}}'; exit; }}\n\
             printf '%s\\n' '0 sixstar v0.1.0 (/sixstar)' '1 slint v1.19.1'\n",
            crate_folders(&folder, &["slint-1.19.1"])
        ),
    );
    let cargo_about = folder.join("cargo-about");
    write_program(
        &cargo_about,
        "#!/bin/sh\nwhile [ \"$1\" != --output-file ]; do shift; done\n\
         echo '- slint 1.19.1, GPL-3.0-only' >\"$2\"\n",
    );
    assert_eq!(
        write_notice(&folder, &folder, &cargo_about),
        (true, String::new())
    );
    let notice = fs::read_to_string(folder.join("notice")).expect("read the notice");
    let (_, source) = notice
        .split_once("Where the source of this program lies:\n")
        .expect("where the source lies");
    let (source, _) = source.split_once("\n\n").expect("a blank line after it");
    assert_eq!(
        source,
        "- SixStar, at the commit it is built from:\n  \
         https://github.com/cld0x67/sixstar/tree/0123456789abcdef0123456789abcdef01234567\n\
         - each crate below, at the version named: https://crates.io/crates/<name>/<version>"
    );
}

#[test]
fn desktop_file_and_icon_carry_the_application_id() {
    let desktop_file = repository()
        .join("packaging")
        .join(format!("{APP_ID}.desktop"));
    let text = fs::read_to_string(desktop_file).expect("read the desktop file");
    for line in [
        "Name=SixStar".to_owned(),
        "Exec=sixstar".to_owned(),
        format!("Icon={APP_ID}"),
        format!("StartupWMClass={APP_ID}"),
    ] {
        assert!(text.lines().any(|other| other == line), "{line}");
    }

    let program = fs::read(env!("CARGO_BIN_EXE_sixstar")).expect("read the program");
    assert!(
        program
            .windows(APP_ID.len())
            .any(|bytes| bytes == APP_ID.as_bytes()),
        "the window has another id"
    );

    let icon = repository()
        .join("assets/icons/hicolor/256x256/apps")
        .join(format!("{APP_ID}.png"));
    let icon = fs::read(icon).expect("read the icon");
    let mut size = [0, 0, 1, 0].repeat(2);
    size.splice(0..0, *b"IHDR");
    assert_eq!(icon[12..24], size, "256 x 256 pixels");
    assert!(icon == fs::read(repository().join("assets/icon-256.png")).expect("256 px export"));
}

/// The AppImage that `packaging/build-linux.sh` made, and its archive unpacked into `folder`.
fn release(folder: &Path) -> (PathBuf, PathBuf) {
    let name = format!("sixstar-{}-x86_64", env!("CARGO_PKG_VERSION"));
    let release = repository().join("target/package/release");
    let status = Command::new("tar")
        .arg("--extract")
        .arg("--file")
        .arg(release.join(format!("{name}.tar.gz")))
        .arg("--directory")
        .arg(folder)
        .status()
        .expect("start tar");
    assert!(status.success(), "{status}");
    (release.join(format!("{name}.AppImage")), folder.join(name))
}

/// Every file below `root`, by its path from there, with its bytes.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("list the folder") {
            let path = entry.expect("read the folder").path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = fs::read(&path).expect("read the file");
                let name = path.strip_prefix(root).expect("below the root").to_owned();
                found.insert(name, bytes);
            }
        }
    }
    found
}

#[test]
#[ignore = "needs what packaging/build-linux.sh makes"]
fn appimage_is_the_program_with_its_desktop_file_after_it() {
    let folder = empty_folder("released-appimage");
    let (appimage, unpacked) = release(&folder);
    let file = fs::read(&appimage).expect("read the AppImage");
    assert_eq!(file[8..11], *b"AI\x02", "the mark of an AppImage of type 2");

    // AppImage tools look for the image right after the ELF's section headers.
    let field = |at: usize, size: usize| -> u64 {
        let mut bytes = [0; 8];
        bytes[..size].copy_from_slice(&file[at..at + size]);
        u64::from_le_bytes(bytes)
    };
    let end = field(0x28, 8) + field(0x3a, 2) * field(0x3c, 2);
    let end = usize::try_from(end).expect("an offset");

    let program = fs::read(unpacked.join("bin/sixstar")).expect("read the program");
    assert_eq!(
        end,
        program.len(),
        "the image starts where the program ends"
    );
    let mut marked = program;
    marked[8..11].copy_from_slice(b"AI\x02");
    assert!(
        file[..end] == marked,
        "the AppImage holds something besides the program"
    );

    let unsquashfs = folder.join("unsquashfs");
    symlink(
        repository().join("target/package/tools/mksquashfs"),
        &unsquashfs,
    )
    .expect("link the unpacker");
    let image = folder.join("image");
    let unpacked_image = Command::new(&unsquashfs)
        .args([
            "-quiet",
            "-no-progress",
            "-offset",
            &end.to_string(),
            "-dest",
        ])
        .args([&image, &appimage])
        .status()
        .expect("start unsquashfs");
    assert!(unpacked_image.success(), "{unpacked_image}");

    let mut top: Vec<_> = fs::read_dir(&image)
        .expect("list the image")
        .map(|entry| entry.expect("read the image").file_name())
        .collect();
    top.sort();
    let desktop_file = format!("{APP_ID}.desktop");
    let icon_file = format!("{APP_ID}.png");
    assert_eq!(top, [".DirIcon", &desktop_file, &icon_file, "usr"]);
    let desktop = fs::read(repository().join("packaging").join(&desktop_file))
        .expect("read the desktop file");
    assert!(fs::read(image.join(&desktop_file)).expect("its desktop file") == desktop);
    let icon = fs::read(
        repository()
            .join("assets/icons/hicolor/256x256/apps")
            .join(&icon_file),
    )
    .expect("read the icon");
    for name in [".DirIcon", &icon_file] {
        assert!(
            fs::read(image.join(name)).expect("its icon") == icon,
            "{name}"
        );
    }
    assert!(
        files(&image.join("usr/share")) == files(&unpacked.join("share")),
        "the AppImage and the archive carry other licences or icons"
    );

    let commit = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repository())
        .output()
        .expect("start git");
    let commit = String::from_utf8(commit.stdout).expect("a hash");
    let notice =
        fs::read_to_string(unpacked.join("share/licenses/sixstar/THIRD-PARTY-NOTICES.txt"))
            .expect("read the notice");
    for line in [
        format!("  https://github.com/cld0x67/sixstar/tree/{commit}"),
        "- each crate below, at the version named: https://crates.io/crates/<name>/<version>\n"
            .to_owned(),
    ] {
        assert!(notice.contains(&line), "{line}");
    }
}

/// Starts the released AppImage with `--version` in `command`, which runs `sh -c` with the
/// AppImage as `$0` after the script `prepare`; it must exit with 0 only when the state is made.
fn answer_in(command: &mut Command, prepare: &str, appimage: &Path) -> String {
    let output = command
        .args(["sh", "-c"])
        .arg(format!("{prepare} || exit 99\nexec \"$0\" --version"))
        .arg(appimage)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("start the AppImage");
    assert!(output.status.success(), "{prepare}: {output:?}");
    String::from_utf8(output.stdout).expect("UTF-8 on stdout")
}

#[test]
#[ignore = "needs what packaging/build-linux.sh makes, bwrap and user namespaces"]
fn appimage_starts_whatever_state_tmp_is_in() {
    let folder = empty_folder("tmp-states");
    let (appimage, _) = release(&folder);
    let answer = format!("sixstar {}\n", env!("CARGO_PKG_VERSION"));
    let no_fuse = "[ ! -e /dev/fuse ]";

    let mut read_only = Command::new("bwrap");
    read_only.args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]);
    read_only.args(["--tmpfs", "/tmp", "--remount-ro", "/tmp", "--"]);
    // A redirection that fails on `:` would end the shell, so each stands in a subshell.
    let prepare =
        format!("{no_fuse} && ! (: >/tmp/file) 2>/dev/null && ! (: >\"$0.next\") 2>/dev/null");
    assert_eq!(
        answer_in(&mut read_only, &prepare, &appimage),
        answer,
        "read-only"
    );

    let mut missing = Command::new("bwrap");
    for entry in fs::read_dir("/").expect("list /") {
        let entry = entry.expect("read /");
        let name = entry.file_name();
        if ["dev", "proc", "tmp"]
            .iter()
            .any(|skipped| name == *skipped)
        {
            continue;
        }
        let path = entry.path();
        match fs::read_link(&path) {
            Ok(target) => missing.arg("--symlink").arg(target).arg(&path),
            Err(_) => missing.arg("--ro-bind").arg(&path).arg(&path),
        };
    }
    missing.args(["--dev", "/dev", "--proc", "/proc", "--"]);
    let prepare = format!("{no_fuse} && [ ! -e /tmp ]");
    assert_eq!(
        answer_in(&mut missing, &prepare, &appimage),
        answer,
        "missing"
    );

    // A /tmp of one page, mounted noexec and full, in a mount namespace of its own, where
    // /dev/fuse leads to /dev/null.
    let mut full = Command::new("unshare");
    full.args(["--user", "--map-root-user", "--mount", "--"]);
    let prepare = "mount -t tmpfs -o noexec,size=4k tmpfs /tmp && \
                   printf '#!/bin/sh\\n' >/tmp/program && chmod +x /tmp/program && \
                   ! /tmp/program 2>/dev/null && \
                   { dd if=/dev/zero of=/tmp/fill bs=1k 2>/dev/null; ! (printf x >/tmp/more) 2>/dev/null; } && \
                   { [ ! -e /dev/fuse ] || { mount --bind /dev/null /dev/fuse && \
                     [ \"$(stat -c %t:%T /dev/fuse)\" = 1:3 ]; }; }";
    assert_eq!(
        answer_in(&mut full, prepare, &appimage),
        answer,
        "noexec and full"
    );
}

/// A shell word that holds `path` literally, single quotes included.
fn shell_quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

const NOTICE_COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// A fake cargo whose tree names the crates each target compiles in, which has them in `folder`,
/// and which logs its arguments.
fn notice_cargo_stub(folder: &Path, log: &str) -> String {
    let packages = crate_folders(
        folder,
        &[
            "slint-1.19.1",
            "windows-0.62.2",
            "shared-1.2.3",
            "armonly-2.0.0",
            "intelonly-3.0.0",
        ],
    );
    format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> {log}\n\
         [ \"$1\" != metadata ] || {{ echo '{{{packages}}}'; exit; }}\n\
         target=\n\
         while [ $# -gt 0 ]; do\n\
           case $1 in --target) target=$2; shift 2 ;; *) shift ;; esac\n\
         done\n\
         printf '%s\\n' '0 sixstar v0.1.0 (/sixstar)'\n\
         case $target in\n\
           x86_64-pc-windows-gnu) printf '%s\\n' '1 slint v1.19.1' '1 windows v0.62.2' ;;\n\
           aarch64-apple-darwin) printf '%s\\n' '1 slint v1.19.1' '1 shared v1.2.3' '1 armonly v2.0.0' ;;\n\
           x86_64-apple-darwin) printf '%s\\n' '1 slint v1.19.1' '1 shared v1.2.3' '1 intelonly v3.0.0' ;;\n\
         esac\n"
    )
}

/// A fake cargo-about that logs its arguments and writes a notice for the crates named by the
/// fake cargo, less `omit`.
fn notice_about_stub(omit: Option<&str>, log: &str) -> String {
    let all = [
        "- slint 1.19.1, GPL-3.0-only",
        "- shared 1.2.3, MIT",
        "- armonly 2.0.0, MIT",
        "- intelonly 3.0.0, MIT",
        "- windows 0.62.2, MIT",
    ];
    let kept: Vec<String> = all
        .iter()
        .filter(|line| omit.is_none_or(|name| !line.contains(name)))
        .map(|line| format!("'{line}'"))
        .collect();
    let lines = kept.join(" ");
    format!(
        "#!/bin/sh\n\
         out=\n\
         printf '%s\\n' \"$*\" >> {log}\n\
         while [ $# -gt 0 ]; do\n\
           case $1 in --output-file) out=$2; shift 2 ;; *) shift ;; esac\n\
         done\n\
         printf '%s\\n' {lines} >\"$out\"\n"
    )
}

/// Writes the notice of the repository in `root` for the given target triples.
fn write_notice_for(
    folder: &Path,
    root: &Path,
    cargo_about: &Path,
    targets: &[&str],
) -> (bool, String) {
    run(
        Command::new(root.join("packaging/notices.sh"))
            .arg(folder.join("notice"))
            .arg(cargo_about)
            .arg(NOTICE_COMMIT)
            .args(targets),
        folder,
    )
}

/// Writes the notice in `folder` for the crates made in `folder/registry`, each named
/// `name-version`, where cargo-about lists Slint and `about`.
fn notice_on(folder: &Path, crates: &[&str], about: &str) -> (bool, String) {
    let mut tree = "0 sixstar v0.1.0 (/sixstar)\n1 slint v1.19.1\n".to_owned();
    for name in crates {
        let (name, version) = name.rsplit_once('-').expect("a version");
        writeln!(tree, "1 {name} v{version}").expect("write the tree");
    }
    write(&folder.join("tree"), &tree);
    write(
        &folder.join("about"),
        &format!("- slint 1.19.1, GPL-3.0-only\n%% end of this licence %%\n{about}"),
    );
    let all: Vec<&str> = crates.iter().copied().chain(["slint-1.19.1"]).collect();
    write(
        &folder.join("metadata"),
        &format!("{{{}}}", crate_folders(folder, &all)),
    );
    write_program(
        &folder.join("cargo"),
        &format!("#!/bin/sh\nexec cat {}/\"$1\"\n", shell_quoted(folder)),
    );
    let cargo_about = folder.join("cargo-about");
    write_program(
        &cargo_about,
        &format!(
            "#!/bin/sh\nwhile [ \"$1\" != --output-file ]; do shift; done\ncp {} \"$2\"\n",
            shell_quoted(&folder.join("about"))
        ),
    );
    if folder.join("notice").exists() {
        fs::remove_file(folder.join("notice")).expect("remove the notice");
    }
    write_notice(folder, folder, &cargo_about)
}

/// Protects the makers of the fonts, and whoever publishes a package without their licence.
#[test]
fn font_inside_a_crate_stands_in_the_notice_or_stops_it() {
    let folder = empty_folder("crate-font");
    copy_packaging(&folder);
    let crates = ["sctk-adwaita-0.10.1", "other-1.0.0"];
    let about = "- sctk-adwaita 0.10.1, MIT\n- other 1.0.0, MIT\n";
    let registry = folder.join("registry");
    write(
        &registry.join("sctk-adwaita-0.10.1/src/title/Cantarell-Regular.ttf"),
        "",
    );
    // A test's font is not compiled in.
    write(&registry.join("other-1.0.0/tests/fonts/Tried.ttf"), "");
    assert_eq!(notice_on(&folder, &crates, about), (true, String::new()));
    let notice = fs::read_to_string(folder.join("notice")).expect("read the notice");
    let (_, font) = notice
        .split_once("- Cantarell-Regular.ttf, inside the crate sctk-adwaita 0.10.1\n\n")
        .expect("the font");
    assert!(
        font.starts_with("Copyright (c) 2009-2011, Understanding Limited"),
        "{font}"
    );

    write(&registry.join("other-1.0.0/src/Bundled.otf"), "");
    assert_eq!(
        notice_on(&folder, &crates, about),
        (
            false,
            "notices: packaging/licences/index.txt does not name the font: \
             other-1.0.0/src/Bundled.otf\n"
                .to_owned()
        )
    );
    assert!(!folder.join("notice").exists());
}

/// Protects the makers of the crates, whose licences ask for their copyright line.
#[test]
fn crate_whose_licence_names_no_maker_gets_its_text_or_stops_the_notice() {
    let folder = empty_folder("maker");
    copy_packaging(&folder);
    let open = "\n\nCopyright (c) <year> <copyright holders>\n%% end of this licence %%\n";
    let registry = folder.join("registry");
    write(
        &registry.join("own-1.0.0/license-mit"),
        "Copyright (c) 2020 Its Maker\n",
    );
    let about = format!("- own 1.0.0, MIT\n- taffy 0.15.1, MIT{open}");
    assert_eq!(
        notice_on(&folder, &["own-1.0.0", "taffy-0.15.1"], &about),
        (true, String::new())
    );
    let notice = fs::read_to_string(folder.join("notice")).expect("read the notice");
    for text in [
        "- own 1.0.0, license-mit\n\nCopyright (c) 2020 Its Maker\n",
        "- taffy 0.15.1, MIT\n\nMIT License\n\nCopyright (c) 2018 Visly Inc.\n",
    ] {
        assert!(notice.contains(text), "the notice lacks {text}");
    }
    assert!(!notice.contains("<copyright holders>"), "an open line");

    // A file of its own that leaves the line open says no more.
    write(
        &registry.join("bare-2.0.0/LICENSE"),
        "Copyright (c) [year] [fullname]\n",
    );
    assert_eq!(
        notice_on(
            &folder,
            &["bare-2.0.0"],
            &format!("- bare 2.0.0, MIT{open}")
        ),
        (
            false,
            "notices: no text names the maker of: bare 2.0.0\n".to_owned()
        )
    );
    assert!(!folder.join("notice").exists());
}

/// Protects the makers of files under a licence that the crate around them does not name.
#[test]
fn files_under_another_licence_bring_its_text() {
    let folder = empty_folder("other-licence");
    copy_packaging(&folder);
    let about = "- protocols 1.0.0, MIT\n\nCopyright (c) 2015 A Maker\n";
    let inside = folder.join("registry/protocols-1.0.0/kde");
    write(
        &inside.join("blur.xml"),
        "SPDX-FileCopyrightText: 2015 Another Maker\n\nSPDX-License-Identifier: LGPL-2.1-or-later\n",
    );
    assert_eq!(
        notice_on(&folder, &["protocols-1.0.0"], about),
        (
            false,
            "notices: the text of LGPL-2.1 is in no crate\n".to_owned()
        )
    );
    assert!(!folder.join("notice").exists());

    write(
        &inside.join("COPYING.LIB"),
        "  GNU LESSER GENERAL PUBLIC LICENSE\n      Version 2.1, February 1999\n",
    );
    assert_eq!(
        notice_on(&folder, &["protocols-1.0.0"], about),
        (true, String::new())
    );
    let notice = fs::read_to_string(folder.join("notice")).expect("read the notice");
    for text in [
        "- protocols 1.0.0, kde/COPYING.LIB\n\n  GNU LESSER GENERAL PUBLIC LICENSE\n",
        "- protocols 1.0.0, kde/blur.xml\n    2015 Another Maker\n",
    ] {
        assert!(notice.contains(text), "the notice lacks {text}");
    }
}

/// Protects the release: one build must not take away what another made, nor leave files of an
/// older commit beside new ones.
#[test]
fn builds_of_one_commit_share_the_release_folder() {
    let folder = empty_folder("shared-release");
    let release = folder.join("out/release");
    let status = folder.join("status");
    let build = |commit: &str, changed: &str, pattern: &str, file: &str| {
        write(&status, changed);
        write_program(
            &folder.join("programs/git"),
            &format!(
                "#!/bin/sh\n\
                 case \"$*\" in\n\
                   'status --porcelain') cat {} ;;\n\
                   *) echo {commit} ;;\n\
                 esac\n",
                shell_quoted(&status)
            ),
        );
        write(&folder.join("stage/release").join(file), commit);
        let (passed, message) = run(
            Command::new("bash")
                .arg("-c")
                .arg(
                    "set -euo pipefail\n\
                     die() { echo \"$1\" >&2; exit 1; }\n\
                     . \"$1/packaging/fetch.sh\"\n\
                     . \"$1/packaging/release.sh\"\n\
                     out=$2/out stage=$2/stage\n\
                     clear_release \"$3\"\n\
                     add_to_release",
                )
                .arg("build")
                .args([repository(), &folder])
                .arg(pattern),
            &folder.join("programs"),
        );
        assert!(passed, "{message}");
        let sums = Command::new("sha256sum")
            .args(["--check", "--strict", "--quiet", "SHA256SUMS"])
            .current_dir(&release)
            .status()
            .expect("start sha256sum");
        assert!(sums.success(), "{sums}");
        let sums = fs::read_to_string(release.join("SHA256SUMS")).expect("read the sums");
        let summed: Vec<String> = sums
            .lines()
            .map(|line| line.split_once("  ").expect("a sum").1.to_owned())
            .collect();
        let mut found: Vec<String> = files(&release)
            .into_keys()
            .map(|path| path.display().to_string())
            .filter(|name| name != "SHA256SUMS")
            .collect();
        found.sort();
        assert_eq!(summed, found);
        found
    };
    assert_eq!(build("one", "", "*.zip", "win-1.zip"), ["win-1.zip"]);
    assert_eq!(
        build("one", "", "*.AppImage", "lin-1.AppImage"),
        ["lin-1.AppImage", "win-1.zip"]
    );
    // The same system again: its older file goes, the other system's stays.
    assert_eq!(
        build("one", "", "*.zip", "win-2.zip"),
        ["lin-1.AppImage", "win-2.zip"]
    );
    assert_eq!(build("two", "", "*.zip", "win-2.zip"), ["win-2.zip"]);
    // Files that no commit holds: the build starts the release folder over, so what the clean
    // commit left does not stay beside it.
    assert_eq!(
        build("two", " M Cargo.toml", "*.AppImage", "lin-2.AppImage"),
        ["lin-2.AppImage"]
    );
    // The clean commit again: the uncommitted build's file goes too.
    assert_eq!(build("two", "", "*.zip", "win-2.zip"), ["win-2.zip"]);
}

#[test]
fn windows_resources_carry_the_icon_version_and_manifest() {
    let version = env!("CARGO_PKG_VERSION");
    let manifest =
        fs::read_to_string(repository().join("packaging/sixstar.exe.manifest")).expect("read");
    for token in [
        "level=\"asInvoker\"",
        "true/pm",
        "PerMonitorV2",
        "longPathAware",
        "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}",
    ] {
        assert!(manifest.contains(token), "the manifest lacks {token}");
    }
    assert!(
        manifest.contains(&format!("version=\"{version}.0\"")),
        "the manifest names another version"
    );

    let ico = fs::read(repository().join("packaging/sixstar.ico")).expect("read the icon");
    assert_eq!(&ico[..6], &[0, 0, 1, 0, 6, 0], "an ICO of six images");
    let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
    let mut sizes = Vec::new();
    for index in 0..count {
        let at = 6 + index * 16;
        let width = if ico[at] == 0 {
            256
        } else {
            u32::from(ico[at])
        };
        let height = if ico[at + 1] == 0 {
            256
        } else {
            u32::from(ico[at + 1])
        };
        assert_eq!(width, height, "icon {index}");
        sizes.push(width);
    }
    sizes.sort_unstable();
    assert_eq!(sizes, [16, 32, 48, 64, 128, 256]);
}

#[test]
fn macos_bundle_carries_the_plist_keys_and_iconset() {
    let plist = fs::read_to_string(repository().join("packaging/Info.plist")).expect("read");
    let version = env!("CARGO_PKG_VERSION");
    for (key, wanted) in [
        ("CFBundleName", "SixStar"),
        ("CFBundleDisplayName", "SixStar"),
        ("CFBundleIdentifier", APP_ID),
        ("CFBundleExecutable", "sixstar"),
        ("CFBundleShortVersionString", version),
        ("CFBundleVersion", version),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleIconFile", "icon.icns"),
        ("CFBundleInfoDictionaryVersion", "6.0"),
        ("LSMinimumSystemVersion", "11.0"),
        ("LSApplicationCategoryType", "public.app-category.games"),
        ("NSHighResolutionCapable", "true"),
    ] {
        assert_eq!(plist_value(&plist, key).as_deref(), Some(wanted), "{key}");
    }
    for (name, width) in [
        ("icon_16x16.png", 16),
        ("icon_16x16@2x.png", 32),
        ("icon_32x32.png", 32),
        ("icon_32x32@2x.png", 64),
        ("icon_128x128.png", 128),
        ("icon_128x128@2x.png", 256),
        ("icon_256x256.png", 256),
        ("icon_256x256@2x.png", 512),
        ("icon_512x512.png", 512),
        ("icon_512x512@2x.png", 1024),
    ] {
        let path = repository().join("packaging/sixstar.iconset").join(name);
        assert_eq!(png_size(&path), (width, width), "{name}");
    }
}

#[test]
fn search_reaches_zip_archives_and_app_bundles() {
    let folder = empty_folder("windows-macos-files");
    let app = folder.join("SixStar.app/Contents");
    write(&app.join("MacOS/sixstar"), "neutral program");
    assert_eq!(
        search(&folder, "somebody", &folder.join("SixStar.app")),
        (true, String::new())
    );
    write(&app.join("Info.plist"), "made on somebody");
    let (passed, message) = search(&folder, "somebody", &folder.join("SixStar.app"));
    assert!(
        !passed
            && message.contains("tells who built it")
            && message.contains("SixStar.app/Contents/Info.plist"),
        "{message}"
    );

    let neutral = folder.join("neutral.zip");
    write_zip(&neutral, &[("SixStar.app/Contents/Info.plist", "neutral")]);
    assert_eq!(search(&folder, "somebody", &neutral), (true, String::new()));

    let named = folder.join("named.zip");
    write_zip(&named, &[("of-somebody/file", "neutral")]);
    let (passed, message) = search(&folder, "somebody", &named);
    assert!(
        !passed && message.contains("tells who built it") && message.contains("named.zip"),
        "{message}"
    );

    let content = folder.join("content.zip");
    write_zip(
        &content,
        &[("SixStar.app/Contents/MacOS/sixstar", "built by somebody")],
    );
    let (passed, message) = search(&folder, "somebody", &content);
    assert!(
        !passed && message.contains("tells who built it") && message.contains("content.zip"),
        "{message}"
    );

    let exe = folder.join("sixstar.exe");
    write(&exe, "\0MZ\0PE\0somebody\0");
    let (passed, message) = search(&folder, "somebody", &exe);
    assert!(
        !passed && message.contains("tells who built it") && message.contains("sixstar.exe"),
        "{message}"
    );
}

#[test]
fn notice_lists_the_crates_of_the_windows_target() {
    let folder = empty_folder("notice-windows-target");
    copy_packaging(&folder);
    let log = shell_quoted(&folder.join("cargo.log"));
    write_program(&folder.join("cargo"), &notice_cargo_stub(&folder, &log));
    let about = folder.join("cargo-about");
    let about_log = shell_quoted(&folder.join("about.log"));
    write_program(&about, &notice_about_stub(None, &about_log));
    assert_eq!(
        write_notice_for(&folder, &folder, &about, &["x86_64-pc-windows-gnu"]),
        (true, String::new())
    );
    let notice = fs::read_to_string(folder.join("notice")).expect("read the notice");
    assert!(notice.contains("- windows 0.62.2, MIT"), "{notice}");
    let cargo_log = fs::read_to_string(folder.join("cargo.log")).expect("read cargo.log");
    assert!(
        cargo_log
            .lines()
            .any(|line| line.contains("--target x86_64-pc-windows-gnu")),
        "{cargo_log}"
    );
    let about_log = fs::read_to_string(folder.join("about.log")).expect("read about.log");
    assert!(
        about_log.contains("--target x86_64-pc-windows-gnu"),
        "{about_log}"
    );
}

#[test]
fn notice_refuses_a_crate_missing_for_any_target() {
    for (case, targets, omit, missing) in [
        (
            "windows",
            &["x86_64-pc-windows-gnu"][..],
            "windows",
            "windows v0.62.2",
        ),
        (
            "aarch64",
            &["aarch64-apple-darwin"][..],
            "armonly",
            "armonly v2.0.0",
        ),
        (
            "x86_64",
            &["x86_64-apple-darwin"][..],
            "intelonly",
            "intelonly v3.0.0",
        ),
    ] {
        let folder = empty_folder(&format!("notice-missing-{case}"));
        copy_packaging(&folder);
        let log = shell_quoted(&folder.join("cargo.log"));
        write_program(&folder.join("cargo"), &notice_cargo_stub(&folder, &log));
        let about = folder.join("cargo-about");
        let about_log = shell_quoted(&folder.join("about.log"));
        write_program(&about, &notice_about_stub(Some(omit), &about_log));
        let (passed, message) = write_notice_for(&folder, &folder, &about, targets);
        assert!(!passed, "{case} passed");
        assert!(
            message.starts_with("notices: not in the notice: ") && message.contains(missing),
            "{case}: {message}"
        );
        assert!(!folder.join("notice").exists(), "{case}");
    }
}

#[test]
fn notice_lists_the_macos_slices_once_each() {
    let folder = empty_folder("notice-macos");
    copy_packaging(&folder);
    let log = shell_quoted(&folder.join("cargo.log"));
    write_program(&folder.join("cargo"), &notice_cargo_stub(&folder, &log));
    let about = folder.join("cargo-about");
    let about_log = shell_quoted(&folder.join("about.log"));
    write_program(&about, &notice_about_stub(None, &about_log));
    assert_eq!(
        write_notice_for(
            &folder,
            &folder,
            &about,
            &[
                "aarch64-apple-darwin",
                "x86_64-apple-darwin",
                "aarch64-apple-darwin"
            ]
        ),
        (true, String::new())
    );
    let notice = fs::read_to_string(folder.join("notice")).expect("read the notice");
    assert_eq!(notice.matches("- shared 1.2.3, MIT").count(), 1, "{notice}");
    let cargo_log = fs::read_to_string(folder.join("cargo.log")).expect("read cargo.log");
    let trees: Vec<_> = cargo_log
        .lines()
        .filter(|line| line.starts_with("tree "))
        .collect();
    assert_eq!(trees.len(), 2, "{cargo_log}");
    assert!(
        trees
            .iter()
            .any(|line| line.contains("--target aarch64-apple-darwin")),
        "{cargo_log}"
    );
    assert!(
        trees
            .iter()
            .any(|line| line.contains("--target x86_64-apple-darwin")),
        "{cargo_log}"
    );
    let about_log = fs::read_to_string(folder.join("about.log")).expect("read about.log");
    assert_eq!(
        about_log.matches("--target aarch64-apple-darwin").count(),
        1,
        "{about_log}"
    );
    assert_eq!(
        about_log.matches("--target x86_64-apple-darwin").count(),
        1,
        "{about_log}"
    );
}

#[test]
fn windows_build_packages_and_checks_the_program() {
    let stand = windows_stand("windows-build");
    let mut build = Command::new(stand.root.join("packaging/build-windows.sh"));
    build.env("TZ", "XXX-05").env_remove("SOURCE_DATE_EPOCH");
    let (passed, message) = run(&mut build, &stand.programs);
    assert!(passed, "{message}");
    let version = env!("CARGO_PKG_VERSION");
    let release = stand.root.join("target/package/release");
    let zip_name = format!("sixstar-{version}-windows-x86_64.zip");
    let zip = release.join(&zip_name);
    let exe = release.join("sixstar.exe");
    assert!(exe.is_file());
    assert!(zip.is_file());

    let log = fs::read_to_string(stand.root.join("fixtures/cargo.log")).expect("read cargo.log");
    assert!(
        log.contains("build --release --locked --bin sixstar --target x86_64-pc-windows-gnu"),
        "{log}"
    );
    assert!(log.contains("[target.x86_64-pc-windows-gnu]"), "{log}");
    assert!(log.contains("target-feature=+crt-static"), "{log}");
    assert!(log.contains("--remap-path-prefix="), "{log}");
    assert!(log.contains("-ffile-prefix-map="), "{log}");

    let entries = zip_entries(&zip);
    let prefix = format!("sixstar-{version}-windows-x86_64/");
    for name in [
        "sixstar.exe",
        "LICENSE",
        "THIRD-PARTY-NOTICES.txt",
        "RUST-STANDARD-LIBRARY.html",
        "MINGW-W64-RUNTIME.txt",
        "OFL-Oswald.txt",
        "OFL-Barlow.txt",
        "Dejavu-LICENSE.txt",
    ] {
        assert!(
            entries.contains_key(&format!("{prefix}{name}")),
            "the zip lacks {name}"
        );
    }
    assert_eq!(
        entries[&format!("{prefix}sixstar.exe")],
        fs::read(&exe).expect("read the exe")
    );
    // The zip holds the commit's time in UTC (1700000000 is 2023-11-14 22:13:20 UTC), though
    // this computer's TZ is five hours ahead, so the times tell no time zone.
    let times = zip_times(&zip);
    assert_eq!(times.len(), entries.len(), "entries without a time");
    for (name, time) in &times {
        assert_eq!(*time, [2023, 11, 14, 22, 13, 20], "{name}");
    }
    let notice = String::from_utf8(entries[&format!("{prefix}THIRD-PARTY-NOTICES.txt")].clone())
        .expect("UTF-8 notice");
    for text in [
        "GPL-3.0-only",
        "SIL OPEN FONT LICENSE",
        "- slint 1.19.1, GPL-3.0-only",
        "MINGW-W64-RUNTIME.txt beside this file",
    ] {
        assert!(notice.contains(text), "the notice lacks {text}");
    }
    let runtime = String::from_utf8(entries[&format!("{prefix}MINGW-W64-RUNTIME.txt")].clone())
        .expect("UTF-8 text");
    for text in [
        "Copyright (c) 2009 by the mingw-w64 project",
        "(C) 2010 Lockless Inc.",
    ] {
        assert!(runtime.contains(text), "the runtime's text lacks {text}");
    }

    let sums = fs::read_to_string(release.join("SHA256SUMS")).expect("read the sums");
    let listed: Vec<_> = sums
        .lines()
        .map(|line| line.split_once("  ").expect("a sum and a name"))
        .map(|(hash, name)| (name.to_owned(), hash.to_owned()))
        .collect();
    assert_eq!(
        listed
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [zip_name.as_str(), "sixstar.exe"]
    );
    for (name, hash) in &listed {
        assert_eq!(hash, &sha256_file(&release.join(name)), "{name}");
    }
}

#[test]
fn windows_build_refuses_a_program_that_misses_a_property() {
    let stand = windows_stand("windows-red");
    let manifest = fs::read_to_string(repository().join("packaging/sixstar.exe.manifest"))
        .expect("read the manifest");
    for (case, expected) in [
        ("console", "not a Windows GUI program"),
        ("runtime", "runtime DLL"),
        ("version", "does not carry version"),
        ("manifest", "manifest lacks"),
        ("icons", "icon images"),
    ] {
        write_windows_fixtures(&stand.root, case, &manifest);
        let (passed, message) = run(
            &mut Command::new(stand.root.join("packaging/build-windows.sh")),
            &stand.programs,
        );
        assert!(!passed, "{case} passed");
        assert!(message.contains(expected), "{case}: {message}");
        assert!(
            !stand.root.join("target/package/release").exists(),
            "{case}: kept a release"
        );
        assert!(
            !stand.root.join("target/package/lock").exists(),
            "{case}: kept the lock"
        );
    }
}

/// Protects whoever publishes the zip: the runtime's licence asks for its text in every copy.
#[test]
fn windows_build_refuses_without_the_licence_of_the_runtime() {
    let stand = windows_stand("windows-runtime-licence");
    let text = stand.root.join(MINGW_TEXT);
    fs::remove_file(&text).expect("remove the text");
    // A text of something else in its place says nothing about the runtime.
    for other in [None, Some("another text")] {
        if let Some(other) = other {
            write(&text, other);
        }
        let (passed, message) = run(
            &mut Command::new(stand.root.join("packaging/build-windows.sh")),
            &stand.programs,
        );
        assert!(
            !passed && message.contains("no licence text of the MinGW-w64 runtime under"),
            "{message}"
        );
        assert!(!stand.root.join("target/package/release").exists());
    }
}

#[test]
fn windows_build_never_uses_a_download_with_another_hash() {
    // Other bytes where a kept download lies: a good build replaces them with the pinned file.
    let stand = windows_stand("windows-hash-kept");
    let tools = stand.root.join("target/package/tools");
    write(&tools.join("cargo-about.tar.gz"), "something else");
    let (passed, message) = run(
        &mut Command::new(stand.root.join("packaging/build-windows.sh")),
        &stand.programs,
    );
    assert!(passed, "{message}");
    assert_eq!(
        sha256_file(&tools.join("cargo-about.tar.gz")),
        sha256_file(&stand.root.join("fixtures/cargo-about.tar.gz")),
        "the kept download stayed"
    );

    let stand = windows_stand("windows-hash");
    write(
        &stand.root.join("packaging/downloads.txt"),
        "0000000000000000000000000000000000000000000000000000000000000000 cargo-about.tar.gz https://example.invalid/cargo-about.tar.gz\n",
    );
    let (passed, message) = run(
        &mut Command::new(stand.root.join("packaging/build-windows.sh")),
        &stand.programs,
    );
    assert!(!passed, "a download with another hash passed");
    assert!(
        message.contains("is not the file that packaging/downloads.txt names"),
        "{message}"
    );
    let left: Vec<_> = fs::read_dir(stand.root.join("target/package/tools"))
        .expect("list the tools")
        .map(|entry| entry.expect("read the folder").file_name())
        .collect();
    assert_eq!(left, ["cargo-about.tar.gz.part"]);
    assert!(!stand.root.join("target/package/release").exists());
}

#[test]
fn windows_build_refuses_cargo_settings_that_change_its_flags() {
    let stand = windows_stand("windows-rustflags");
    let home = stand.root.join("cargo-home");
    write(
        &home.join("config.toml"),
        "# rustflags = [\"-C\", \"target-cpu=native\"]\n[build]\nrustc-wrapper = \"wrapper\"\n",
    );
    let build = |cargo_home: &Path| {
        let mut command = Command::new(stand.root.join("packaging/build-windows.sh"));
        command.env("CARGO_HOME", cargo_home);
        run(&mut command, &stand.programs)
    };
    // A config that sets no rustflags changes no flag and lets the build run.
    let (passed, message) = build(&home);
    assert!(passed, "{message}");

    // rustflags in the developer's cargo settings would join the target's flags: stop before
    // building, naming the file in one sentence.
    let config = home.join("config.toml");
    write(
        &config,
        "[target.x86_64-pc-windows-gnu]\nrustflags = [\"-C\", \"target-cpu=native\"]\n",
    );
    let (passed, message) = build(&home);
    assert!(!passed, "cargo settings with rustflags passed");
    assert_eq!(message.lines().count(), 1, "{message}");
    assert!(message.contains(&config.display().to_string()), "{message}");
    assert!(
        message.contains("rustflags") && !stand.root.join("target/package/lock").exists(),
        "{message}"
    );

    // A checkout's own .cargo/config.toml joins the flags in the same way.
    let config = stand.root.join(".cargo/config.toml");
    write(
        &config,
        "build.rustflags = [\"-C\", \"target-cpu=native\"]\n",
    );
    fs::remove_file(home.join("config.toml")).expect("remove the home config");
    let (passed, message) = build(&home);
    assert!(!passed, ".cargo/config.toml with rustflags passed");
    assert_eq!(message.lines().count(), 1, "{message}");
    assert!(message.contains(&config.display().to_string()), "{message}");
}

/// Two builds in one checkout take one lock folder in the output folder, which every exit
/// removes, Ctrl+C included; a lock left by a killed build names itself and how to remove it.
#[test]
fn two_builds_of_one_checkout_hold_one_lock() {
    let stand = windows_stand("build-lock");
    let out = stand.root.join("target/package");
    let lock = out.join("lock");
    fs::create_dir_all(&lock).expect("leave a lock from a killed build");
    write(&out.join("release/kept.txt"), "kept");
    let (passed, message) = run(
        &mut Command::new(stand.root.join("packaging/build-windows.sh")),
        &stand.programs,
    );
    assert!(!passed, "a build ran beside a held lock");
    assert!(
        message.contains(&lock.display().to_string()) && message.contains("rm -rf"),
        "{message}"
    );
    assert_eq!(
        files(&out.join("release")).into_keys().collect::<Vec<_>>(),
        [PathBuf::from("kept.txt")],
        "a refused build changed the release folder"
    );
    fs::remove_dir_all(&lock).expect("remove the stale lock");
    let (passed, message) = run(
        &mut Command::new(stand.root.join("packaging/build-windows.sh")),
        &stand.programs,
    );
    assert!(passed, "{message}");
    assert!(!lock.exists(), "a finished build kept its lock");

    // Ctrl+C removes the lock too: the script exits through its trap while it waits.
    let folder = empty_folder("build-lock-signal");
    let out = folder.join("out");
    let lock = out.join("lock");
    let ready = folder.join("ready");
    let script = format!(
        "set -euo pipefail\n\
         die() {{ echo \"$1\" >&2; exit 1; }}\n\
         . \"$1/packaging/fetch.sh\"\n\
         . \"$1/packaging/release.sh\"\n\
         out={out} stage={stage}\n\
         lock_release\n\
         echo ready > {ready}\n\
         read -r line\n",
        out = shell_quoted(&out),
        stage = shell_quoted(&folder.join("stage")),
        ready = shell_quoted(&ready),
    );
    let mut child = Command::new("bash")
        .arg("-c")
        .arg(&script)
        .arg("build")
        .args([repository()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the script");
    let took = (0..200).any(|_| {
        if ready.exists() && lock.is_dir() {
            true
        } else {
            std::thread::sleep(std::time::Duration::from_millis(20));
            false
        }
    });
    assert!(took, "the script did not take the lock");
    let sent = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("start kill");
    assert!(sent.success(), "{sent}");
    let status = child.wait().expect("wait for the script");
    assert!(!lock.exists(), "Ctrl+C kept the lock");
    assert_eq!(status.code(), Some(130), "{status:?}");
}

#[test]
fn windows_build_refuses_when_a_tool_is_missing() {
    let folder = empty_folder("windows-tool-missing");
    copy_inputs(&folder);
    let only = folder.join("only");
    fs::create_dir_all(&only).expect("make only");
    for tool in ["bash", "dirname"] {
        symlink(system_program(tool), only.join(tool)).expect("link the tool");
    }
    write_program(&only.join("uname"), "#!/bin/sh\necho 'Linux x86_64'\n");
    for tool in [
        "awk",
        "cargo",
        "curl",
        "git",
        "rustc",
        "sha256sum",
        "strings",
        "tar",
        "unzip",
        "zip",
        "x86_64-w64-mingw32-ar",
        "x86_64-w64-mingw32-gcc",
        "x86_64-w64-mingw32-objdump",
        "x86_64-w64-mingw32-windres",
    ] {
        write_program(&only.join(tool), "#!/bin/sh\nexit 0\n");
    }
    let (passed, message) = run_with_path(
        &mut Command::new(folder.join("packaging/build-windows.sh")),
        &only,
    );
    assert!(!passed, "a missing tool passed");
    assert!(message.contains("wrestool is missing"), "{message}");
}

#[test]
fn macos_build_packages_and_signs_a_universal_app() {
    let stand = macos_stand("macos-build");
    let (passed, message) = run(
        &mut Command::new(stand.root.join("packaging/build-macos.sh")),
        &stand.programs,
    );
    assert!(passed, "{message}");
    let version = env!("CARGO_PKG_VERSION");
    let release = stand.root.join("target/package/release");
    let zip_name = format!("sixstar-{version}-macos-universal.zip");
    let zip = release.join(&zip_name);
    assert!(zip.is_file());
    let sums = fs::read_to_string(release.join("SHA256SUMS")).expect("read the sums");
    assert_eq!(sums, format!("{}  {zip_name}\n", sha256_file(&zip)));

    let log = fs::read_to_string(stand.root.join("fixtures/cargo.log")).expect("read cargo.log");
    assert!(
        log.contains("build --release --locked --bin sixstar --target aarch64-apple-darwin"),
        "{log}"
    );
    assert!(
        log.contains("build --release --locked --bin sixstar --target x86_64-apple-darwin"),
        "{log}"
    );
    assert!(log.contains("--remap-path-prefix="), "{log}");
    assert!(log.contains("-ffile-prefix-map="), "{log}");

    let codesign =
        fs::read_to_string(stand.root.join("fixtures/codesign.log")).expect("read codesign.log");
    assert!(codesign.contains("--force --deep --sign -"), "{codesign}");
    assert!(
        codesign.contains("--verify --strict --verbose=2"),
        "{codesign}"
    );

    let entries = zip_entries(&zip);
    let app = "SixStar.app/Contents/";
    for name in [
        "Info.plist",
        "MacOS/sixstar",
        "Resources/icon.icns",
        "Resources/LICENSE",
        "Resources/THIRD-PARTY-NOTICES.txt",
        "Resources/RUST-STANDARD-LIBRARY.html",
        "Resources/OFL-Oswald.txt",
        "Resources/OFL-Barlow.txt",
        "Resources/Dejavu-LICENSE.txt",
    ] {
        assert!(
            entries.contains_key(&format!("{app}{name}")),
            "the app lacks {name}"
        );
    }
    assert_eq!(
        entries[&format!("{app}Info.plist")],
        fs::read(repository().join("packaging/Info.plist")).expect("read Info.plist")
    );
    let notice =
        String::from_utf8(entries[&format!("{app}Resources/THIRD-PARTY-NOTICES.txt")].clone())
            .expect("UTF-8 notice");
    for text in [
        "GPL-3.0-only",
        "SIL OPEN FONT LICENSE",
        "- slint 1.19.1, GPL-3.0-only",
    ] {
        assert!(notice.contains(text), "the notice lacks {text}");
    }
}

#[test]
fn macos_build_refuses_other_processors() {
    let stand = macos_stand("macos-archs");
    fs::write(stand.root.join("fixtures/archs.txt"), "x86_64\n").expect("write archs");
    let (passed, message) = run(
        &mut Command::new(stand.root.join("packaging/build-macos.sh")),
        &stand.programs,
    );
    assert!(!passed, "a single-processor app passed");
    assert!(
        message.contains("has the processors 'x86_64', not x86_64 arm64"),
        "{message}"
    );
    assert!(!stand.root.join("target/package/release").exists());
}

#[test]
fn macos_build_never_uses_a_download_with_another_hash() {
    let stand = macos_stand("macos-hash");
    write(
        &stand.root.join("packaging/downloads.txt"),
        "0000000000000000000000000000000000000000000000000000000000000000 cargo-about-macos.tar.gz https://example.invalid/cargo-about-macos.tar.gz\n",
    );
    let (passed, message) = run(
        &mut Command::new(stand.root.join("packaging/build-macos.sh")),
        &stand.programs,
    );
    assert!(!passed, "a download with another hash passed");
    assert!(
        message.contains("is not the file that packaging/downloads.txt names"),
        "{message}"
    );
    let left: Vec<_> = fs::read_dir(stand.root.join("target/package/tools"))
        .expect("list the tools")
        .map(|entry| entry.expect("read the folder").file_name())
        .collect();
    assert_eq!(left, ["cargo-about-macos.tar.gz.part"]);
    assert!(!stand.root.join("target/package/release").exists());
}

#[test]
fn macos_build_refuses_when_a_tool_is_missing() {
    let folder = empty_folder("macos-tool-missing");
    copy_inputs(&folder);
    let only = folder.join("only");
    fs::create_dir_all(&only).expect("make only");
    for tool in ["bash", "dirname"] {
        symlink(system_program(tool), only.join(tool)).expect("link the tool");
    }
    write_program(&only.join("uname"), "#!/bin/sh\necho 'Darwin arm64'\n");
    let (passed, message) = run_with_path(
        &mut Command::new(folder.join("packaging/build-macos.sh")),
        &only,
    );
    assert!(!passed, "a missing tool passed");
    assert!(message.contains("awk is missing"), "{message}");
}

#[test]
fn every_download_is_pinned_by_hash() {
    let text = fs::read_to_string(repository().join("packaging/downloads.txt")).expect("read");
    let mut count = 0;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<_> = line.split_whitespace().collect();
        assert_eq!(fields.len(), 3, "{line}");
        assert_eq!(fields[0].len(), 64, "{line}");
        assert!(
            fields[0]
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "{line}"
        );
        assert!(fields[2].starts_with("https://"), "{line}");
        count += 1;
    }
    assert!(count >= 5, "{count} downloads");
}
