//! What SixStar made itself in the folders it prepares larp in (`tools/.setup/larp/`) and, on
//! Windows, a build of the signed list (`tools/.setup/makers/`), told from what a person or larp put
//! there.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
#[cfg(windows)]
use std::fs::File;
use std::fs::{self, Metadata};
#[cfg(windows)]
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::engine::fetch;

use super::TOOLS;
use super::below::{is_link, vanished};
use super::scan::{FILES_FOLDER, Identity, identity_of};

/// The package folders a prepared larp folder is made from: this system's own names, so it never
/// clears a prepared folder the other system made in a shared data folder.
#[cfg(target_os = "linux")]
const PACKAGES: [[&str; 1]; 2] = [["larp"], ["sdl3"]];
#[cfg(target_os = "windows")]
const PACKAGES: [[&str; 1]; 2] = [["larp-windows"], ["sdl3-windows"]];
/// The package folders a link in a prepared larp folder of this system leads into.
#[cfg(target_os = "linux")]
const ROOTS: [&str; 2] = ["larp", "sdl3"];
#[cfg(target_os = "windows")]
const ROOTS: [&str; 2] = ["larp-windows", "sdl3-windows"];

/// What proves an entry of one prepared folder SixStar's own: a link into its tools, or a second
/// name of a file in the versions the folder was made from.
pub(in crate::engine) struct Own {
    sources: HashSet<Identity>,
    roots: Vec<PathBuf>,
    /// The size and place of each file a build's prepared folder can hold a copy of.
    #[cfg(windows)]
    files: Vec<(u64, PathBuf)>,
    /// larp's `options.ini` at the prepared folder's top: the folder and the example's bytes.
    options: Option<(OsString, Vec<u8>)>,
}

impl Own {
    /// Of the prepared folder `name` below the data folder `root`.
    pub(super) fn of(root: &Path, name: &OsStr) -> Self {
        let tools = root.join(TOOLS);
        let mut sources = HashSet::new();
        let mut example = None;
        let mut versions = made_from(name);
        for (folders, version) in PACKAGES.iter().zip(versions.by_ref()) {
            for package in *folders {
                // A clear that was stopped leaves the version under the name it was set aside with.
                for folder in fs::read_dir(tools.join(package))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let name = folder.file_name();
                    if fetch::name_before(&name).or_else(|| name.to_str()) == Some(version) {
                        let files = files_below(&folder.path().join(FILES_FOLDER));
                        if package == PACKAGES[0][0] && example.is_none() {
                            example = files
                                .iter()
                                .find(|(path, _)| path.ends_with("options.example.ini"))
                                .and_then(|(path, _)| fs::read(path).ok());
                        }
                        sources.extend(identities(&files));
                    }
                }
            }
        }
        Self {
            sources,
            roots: vec![
                tools.join(ROOTS[0]),
                tools.join(ROOTS[1]),
                tools.join(".mods").join("current").join("active"),
            ],
            #[cfg(windows)]
            files: Vec::new(),
            options: example.map(|bytes| (name.to_os_string(), bytes)),
        }
    }

    /// Of every prepared folder of the build whose versions lie in `maker`, under whatever name an
    /// update or a removal gave a version. It holds no links into the tools.
    #[cfg(windows)]
    pub(in crate::engine) fn of_build(maker: &Path) -> Self {
        let mut files = Vec::new();
        for version in fs::read_dir(maker).into_iter().flatten().flatten() {
            if version.file_type().is_ok_and(|kind| kind.is_dir()) {
                files.extend(files_below(&version.path().join(FILES_FOLDER)));
            }
        }
        Self {
            sources: identities(&files).collect(),
            roots: Vec::new(),
            files: files
                .into_iter()
                .map(|(path, meta)| (meta.len(), path))
                .collect(),
            options: None,
        }
    }

    /// Whether SixStar placed the file at `path` in a build's prepared folder: as [`Self::made`]
    /// says, or a copy of a release's file, which every one of them is once a person copied the
    /// data folder to another drive.
    #[cfg(windows)]
    pub(in crate::engine) fn placed(&self, path: &Path, meta: &Metadata) -> bool {
        self.made(path, meta)
            || meta.is_file()
                && self.files.iter().any(|(size, source)| {
                    *size == meta.len() && same_bytes(path, source).unwrap_or(false)
                })
    }

    /// Whether SixStar made the file or link at `path`.
    pub(super) fn made(&self, path: &Path, meta: &Metadata) -> bool {
        if is_link(meta) {
            return fs::read_link(path)
                .is_ok_and(|target| self.roots.iter().any(|root| target.starts_with(root)));
        }
        meta.is_file()
            && (identity_of(path, meta).is_some_and(|id| self.sources.contains(&id))
                || self.larp_options(path, meta))
    }

    fn larp_options(&self, path: &Path, meta: &Metadata) -> bool {
        let Some((folder, example)) = &self.options else {
            return false;
        };
        let Some(parent) = path.parent().and_then(Path::file_name) else {
            return false;
        };
        let top = parent == folder.as_os_str() || fetch::name_before(parent) == folder.to_str();
        top && path.ends_with("options.ini")
            && meta.len() == example.len() as u64
            && fs::read(path).is_ok_and(|bytes| &bytes == example)
    }

    /// Whether SixStar made anything below `folder`.
    pub(super) fn made_any(&self, folder: &Path) -> bool {
        let mut stack = vec![folder.to_owned()];
        while let Some(folder) = stack.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if !is_link(&meta) && meta.is_dir() {
                    stack.push(path);
                } else if self.made(&path, &meta) {
                    return true;
                }
            }
        }
        false
    }
}

/// The versions of larp and `SDL3.dll` in a prepared folder's name, whatever a clear or an
/// unfinished setup put around it.
fn made_from(name: &OsStr) -> impl Iterator<Item = &str> {
    let name = fetch::name_before(name)
        .or_else(|| name.to_str())
        .unwrap_or("");
    name.strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(".work"))
        .unwrap_or(name)
        .split('+')
}

/// Whether a switch of the folder `name` in `folders` was cut off. The next start puts such a folder
/// back from its note, `.<name>.pending`, and refuses to go on when it is gone; only that note says
/// whose a folder with `.prior-` in front is.
pub(super) fn is_switching(folders: &Path, name: &OsStr) -> bool {
    if name.as_encoded_bytes().starts_with(b".prior-") {
        // Without the names no note is ruled out.
        let Ok(mut entries) = fs::read_dir(folders) else {
            return true;
        };
        return entries.any(|entry| {
            entry.map_or(true, |entry| {
                entry.file_name().as_encoded_bytes().ends_with(b".pending")
            })
        });
    }
    let mut note = OsString::from(".");
    note.push(name);
    note.push(".pending");
    match fs::symlink_metadata(folders.join(note)) {
        Ok(_) => true,
        Err(error) => !vanished(&error),
    }
}

/// The identities of `files`, but of those the system does not tell.
fn identities(files: &[(PathBuf, Metadata)]) -> impl Iterator<Item = Identity> {
    files
        .iter()
        .filter_map(|(path, meta)| identity_of(path, meta))
}

/// Every regular file below `folder`; links are not followed.
fn files_below(folder: &Path) -> Vec<(PathBuf, Metadata)> {
    let mut files = Vec::new();
    let mut stack = vec![folder.to_owned()];
    while let Some(folder) = stack.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                files.push((path, meta));
            }
        }
    }
    files
}

/// Whether two files hold the same bytes.
#[cfg(windows)]
pub(in crate::engine) fn same_bytes(one: &Path, other: &Path) -> io::Result<bool> {
    const BLOCK: usize = 128 * 1024;
    let (one, other) = (File::open(one)?, File::open(other)?);
    if one.metadata()?.len() != other.metadata()?.len() {
        return Ok(false);
    }
    let mut one = BufReader::with_capacity(BLOCK, one);
    let mut other = BufReader::with_capacity(BLOCK, other);
    loop {
        let (left, right) = (one.fill_buf()?, other.fill_buf()?);
        if left.is_empty() || right.is_empty() {
            return Ok(left.is_empty() && right.is_empty());
        }
        let length = left.len().min(right.len());
        if left[..length] != right[..length] {
            return Ok(false);
        }
        one.consume(length);
        other.consume(length);
    }
}
