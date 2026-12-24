//! larp's official Windows packages in a test's data folder, made of a few small files: whole as a
//! finished download leaves them, and the larp folder that a setup makes of them; and a stand-in
//! for what runs larp's program with administrator rights, which writes the request down. The
//! including module brings the engine in as `engine`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::digest;
use serde_json::{Value, json};

use super::engine::fetch::{Package, Sha256};
use super::engine::hardware::{HeapError, Raised};
use super::engine::setup::{self, Files};

const WAIT: Duration = Duration::from_secs(20);
/// Where a request is written down in the data folder, and where its answer is read.
const REQUESTS: &str = "requests.txt";
const ANSWER: &str = "answer.txt";

/// The folder that larp's archive packs everything in.
const ROOT: &str = "Larp";
const SDL3: &[u8] = b"SDL3 as its maker packed it";

/// A file of a package, by its place below the package's root.
pub(crate) type PackedFile = (&'static str, Vec<u8>);

/// Every part of larp's complete package, with `larp_exe` as its program.
pub(crate) fn larp_package(larp_exe: &[u8]) -> Vec<PackedFile> {
    let mut files = vec![("bin/larp.exe", larp_exe.to_vec())];
    files.extend(
        [
            "bin/shader-replace/a.bin",
            "bin/D3D12/D3D12Core.dll",
            "bin/dlss/nvngx_dlss.dll",
            "bin/fsr/amd_fidelityfx_loader_dx12.dll",
            "bin/msvcp140.dll",
            "bin/vcruntime140.dll",
            "bin/vcruntime140_1.dll",
        ]
        .map(|name| (name, format!("{name} as larp packed it").into_bytes())),
    );
    files
}

/// Leaves both packages of `files` whole in `data`, larp's made of `larp`.
pub(crate) fn place_packages(data: &Path, files: &Files, larp: &[PackedFile]) {
    let below_root: Vec<(PathBuf, &[u8])> = larp
        .iter()
        .map(|(name, bytes)| (Path::new(ROOT).join(name), bytes.as_slice()))
        .collect();
    place(
        data,
        files.larp.as_ref().expect("the official larp's package"),
        &below_root,
    );
    place(data, &files.sdl3, &[(PathBuf::from("SDL3.dll"), SDL3)]);
}

/// Makes the larp folder of `files` in `data` as a setup does, and gives it.
pub(crate) fn place_larp_folder(data: &Path, files: &Files, larp: &[PackedFile]) -> PathBuf {
    let folder = setup::prepared_larp(data, files).expect("the official larp's folder");
    for (name, bytes) in larp {
        write(&folder.join(name), bytes);
    }
    write(&folder.join("bin/SDL3.dll"), SDL3);
    folder
}

fn place(data: &Path, package: &Package, files: &[(PathBuf, &[u8])]) {
    let version = data
        .join("tools")
        .join(&package.name)
        .join(&package.version);
    let entries: Vec<Value> = files
        .iter()
        .map(|(name, bytes)| {
            write(&version.join("files").join(name), bytes);
            let mut sum = [0; 32];
            sum.copy_from_slice(digest::digest(&digest::SHA256, bytes).as_ref());
            json!([
                OsString::from(name),
                { "File": {
                    "size": bytes.len(),
                    "sha256": Sha256::from(sum),
                    "executable": false,
                } },
            ])
        })
        .collect();
    let record = json!({ "sha256": package.sha256, "kind": package.kind, "entries": entries });
    write(&version.join("record.json"), record.to_string().as_bytes());
}

/// Stands in for the fix of the shader heap with administrator rights: writes the request into the
/// data folder that `larp_exe` lies in and runs nothing. It ends once the test wrote its
/// [`answer`] there.
pub(crate) fn asked_for(larp_exe: &Path, mebibytes: u32) -> Result<Raised, HeapError> {
    // `<data>/tools/.setup/larp/<name>/bin/larp.exe`
    let data = larp_exe.ancestors().nth(6).expect("the data folder");
    let requests = data.join(REQUESTS);
    let before = fs::read_to_string(&requests).unwrap_or_default();
    let line = format!("{before}{}|{mebibytes}\n", larp_exe.display());
    fs::write(&requests, line).expect("write the request down");
    let end = Instant::now() + WAIT;
    let command = format!("raise {}", larp_exe.display());
    loop {
        match fs::read_to_string(data.join(ANSWER)).as_deref() {
            Ok("cleared") => return Ok(Raised::Cleared { found: 2048 }),
            Ok("small") => return Ok(Raised::StillSmall { found: 512 }),
            Ok("declined") => return Err(HeapError::Declined { command }),
            _ if Instant::now() > end => return Err(HeapError::Unread { command }),
            _ => thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// Answers the request in `data`: `cleared`, `small` or `declined`.
pub(crate) fn answer(data: &Path, answer: &str) {
    let file = data.join(ANSWER);
    let whole = file.with_extension("new");
    fs::write(&whole, answer).expect("write the answer");
    fs::rename(whole, file).expect("hand it over whole");
}

/// The requests written down in `data`, each `<larp.exe>|<MiB>`.
pub(crate) fn requests_in(data: &Path) -> Vec<String> {
    fs::read_to_string(data.join(REQUESTS))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Waits until a request is written down in `data`: the only one, for `larp_exe` and `mebibytes`.
pub(crate) fn wait_requested(data: &Path, larp_exe: &Path, mebibytes: u32) {
    let end = Instant::now() + WAIT;
    while requests_in(data).is_empty() {
        assert!(Instant::now() < end, "nothing was asked for");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        requests_in(data),
        [format!("{}|{mebibytes}", larp_exe.display())]
    );
}

/// Takes the request in `data` and its answer away.
pub(crate) fn forget_request(data: &Path) {
    for file in [REQUESTS, ANSWER] {
        fs::remove_file(data.join(file)).expect("forget the request");
    }
}

pub(crate) fn write(file: &Path, bytes: &[u8]) {
    fs::create_dir_all(file.parent().expect("a file's folder")).expect("make its folder");
    fs::write(file, bytes).expect("write a file");
}
