//! The scripts that make the files for Linux, on folders made up here.
#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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
        String::from_utf8(stderr).expect("UTF-8 on stderr"),
    )
}

/// Copies what the scripts read from the repository, without the program's own source: the files
/// at the top of each folder, never the folders inside it, which no script reads.
fn copy_packaging(to: &Path) {
    for folder in ["packaging", "ui/fonts/oswald"] {
        let copy = to.join(folder);
        fs::create_dir_all(&copy).expect("make the folder");
        for entry in fs::read_dir(repository().join(folder)).expect("list the folder") {
            let entry = entry.expect("read the folder");
            if entry.file_type().expect("read the entry's type").is_dir() {
                continue;
            }
            fs::copy(entry.path(), copy.join(entry.file_name())).expect("copy the file");
        }
    }
    fs::copy(repository().join("about.toml"), to.join("about.toml")).expect("copy about.toml");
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
    // Unpacks "image of a name" found at the offset it is given into a file that names the user.
    write_program(
        &programs.join("unsquashfs"),
        "#!/bin/sh\n\
         while [ $# -gt 1 ]; do\n\
           case $1 in -offset) offset=$2; shift ;; -dest) dest=$2; shift ;; esac; shift\n\
         done\n\
         [ \"$(tail -c +$((offset + 1)) \"$1\")\" = 'image of a name' ] ||\n\
           { echo \"no image at $offset\" >&2; exit 1; }\n\
         mkdir \"$dest\" && printf '%s%s' some body >\"$dest/file\"\n",
    );
    run(
        Command::new(repository().join("packaging/check-private.sh")).arg(path),
        &programs,
    )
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
            "{APP_ID} /{} https://codeberg.org/{account}/sixstar/raw/branch/list/ \
             https://codeberg.org/api/v1/repos/{account}/sixstar",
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

#[test]
fn search_that_cannot_run_does_not_pass() {
    let folder = empty_folder("cannot-run");
    assert!(!search(&folder, "somebody", &folder.join("missing")).0);

    let broken = folder.join("broken.tar.gz");
    write(&broken, "no archive");
    assert!(!search(&folder, "somebody", &broken).0);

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

#[test]
fn download_with_another_hash_is_never_used() {
    let folder = empty_folder("another-hash");
    copy_packaging(&folder);
    let programs = folder.join("programs");
    write_program(&programs.join("desktop-file-validate"), "#!/bin/sh\n");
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
        "#!/bin/sh\nprintf '%s\\n' '0 sixstar v0.1.0 (/sixstar)' '1 slint v1.19.1'\n",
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
