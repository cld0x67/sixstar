//! umu's runtime (Steam Linux Runtime), placed the way umu 1.4.4 leaves it after its own setup, so
//! that a start needs no network for it.
//!
//! The runtime is fetched below `tools/`; umu's folder in the game's folder holds the copy that
//! runs, where pressure-vessel also keeps what it writes.

use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::inside::Folder;
use super::{Part, SetupError, on_disk};
use crate::engine::fetch::Cancel;
use crate::engine::list::Overrides;

/// A runtime that SixStar brings: the application id a Proton's `toolmanifest.vdf` asks for, umu's
/// name for it and the folder its archive holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Known {
    pub(super) appid: &'static str,
    pub(super) variant: &'static str,
    pub(super) folder: &'static str,
}

/// umu's table in `umu_runtime.py` at 1.4.4, for the runtimes the list can bring.
const KNOWN: [Known; 1] = [Known {
    appid: "4183110",
    variant: "steamrt4",
    folder: "SteamLinuxRuntime_4",
}];

const MANIFEST: &str = "toolmanifest.vdf";
const ENTRY: &str = "_v2-entry-point";
const ENTRY_LINK: &str = "umu";
const MARK: &str = ".installed.ok";
const MARK_CONTENT: &[u8] = b"ok\n";
/// Names the runtime the copy was made from; written last.
const MADE_FROM: &str = ".sixstar-made-from";
/// umu's own folder in `UMU_FOLDERS_PATH`.
const UMU_LOCAL: &str = "umu";

/// The runtime the Proton in `proton` asks for, as the Proton list lets it be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Runtime {
    /// A runtime SixStar brings, placed into umu's folders from `tools/`.
    Brought(Known),
    /// A runtime SixStar does not bring. With the lists off the Proton is tried as it is and
    /// SixStar downloads nothing for it: with the sandbox on, umu has no network and the start
    /// reports what came of it; with it off, umu may fetch the runtime by itself. Without the
    /// lists, [`required`] refuses it.
    Other { appid: Option<String> },
}

/// The runtime that the Proton in `proton` asks for. With the lists off, a Proton that asks for
/// a runtime SixStar does not bring is let through to be tried as it is; SixStar downloads
/// nothing for it, so with the sandbox on umu has no network and the start reports what came of
/// it, and with the sandbox off umu may fetch the runtime by itself. With the lists on, it is
/// refused with [`SetupError::OtherRuntime`].
pub(super) fn required(proton: &Path, overrides: Overrides) -> Result<Runtime, SetupError> {
    let manifest = proton.join(MANIFEST);
    let text = fs::read_to_string(&manifest).map_err(|source| match source.kind() {
        io::ErrorKind::NotFound => SetupError::ProtonGone {
            path: proton.to_owned(),
        },
        _ => on_disk(&manifest, source),
    })?;
    let appid = appid_in(&text);
    if let Some(known) = KNOWN
        .into_iter()
        .find(|known| Some(known.appid) == appid.as_deref())
    {
        return Ok(Runtime::Brought(known));
    }
    if overrides.lists_off() {
        Ok(Runtime::Other { appid })
    } else {
        Err(SetupError::OtherRuntime {
            proton: proton.to_owned(),
            appid,
        })
    }
}

/// The value of `require_tool_appid` in a `toolmanifest.vdf`.
fn appid_in(manifest: &str) -> Option<String> {
    manifest.lines().find_map(|line| {
        let mut words = line.split('"').filter(|word| !word.trim().is_empty());
        (words.next()? == "require_tool_appid").then(|| words.next().map(str::to_owned))?
    })
}

/// Gives umu the runtime below `files` as set up, in umu's folders: a copy of the runtime's files,
/// with umu's link to the entry point and the mark of a finished setup.
///
/// umu writes that mark at every start without network, and pressure-vessel a lock file in the
/// runtime, so the copy has to be writable; the runtime below `tools/` stays as it was fetched
/// whatever the game writes into the copy. A copy is complete once it has its name; `copying` is
/// called before one is made.
pub(super) fn place(
    files: &Path,
    known: Known,
    umu_folders: &Folder,
    cancel: &Cancel,
    copying: &mut dyn FnMut(),
) -> Result<PathBuf, SetupError> {
    let root = files.join(known.folder);
    if !root.join(ENTRY).is_file() {
        return Err(SetupError::Incomplete {
            part: Part::ProtonRuntime,
            missing: Path::new(known.folder).join(ENTRY),
        });
    }
    let local_path = umu_folders.path().join(UMU_LOCAL);
    let placed_path = local_path.join(known.variant);
    let local = umu_folders
        .folder(Path::new(UMU_LOCAL))
        .map_err(|source| on_disk(&local_path, source))?;
    let made_from = local
        .read(&Path::new(known.variant).join(MADE_FROM), 4096)
        .ok()
        .flatten();
    if made_from.as_deref() == Some(root.as_os_str().as_bytes()) {
        return Ok(placed_path);
    }
    copying();

    let work_name = format!(".{}.work", known.variant);
    let on_work = |source| on_disk(&local_path.join(&work_name), source);
    local.remove_all(&work_name).map_err(on_work)?;
    let work = local.folder(Path::new(&work_name)).map_err(on_work)?;
    copy_tree(&root, &work, cancel)?;
    work.replace_link(ENTRY_LINK, Path::new(ENTRY))
        .and_then(|()| work.replace_file(MARK, &mut { MARK_CONTENT }))
        .and_then(|()| work.replace_file(MADE_FROM, &mut root.as_os_str().as_bytes()))
        .and_then(|()| work.sync())
        .map_err(on_work)?;
    local
        .remove_all(known.variant)
        .and_then(|()| local.rename(&work_name, known.variant))
        .and_then(|()| local.sync())
        .map_err(|source| on_disk(&placed_path, source))?;
    Ok(placed_path)
}

/// Copies every file below `from` into `into`, makes its folders and its links.
fn copy_tree(from: &Path, into: &Folder, cancel: &Cancel) -> Result<(), SetupError> {
    for entry in fs::read_dir(from).map_err(|source| on_disk(from, source))? {
        if cancel.is_cancelled() {
            return Err(SetupError::Cancelled);
        }
        let entry = entry.map_err(|source| on_disk(from, source))?;
        let source = entry.path();
        let name = entry.file_name();
        let target = into.path().join(&name);
        let on_target = |error| on_disk(&target, error);
        let kind = entry.file_type().map_err(|error| on_disk(&source, error))?;
        if kind.is_dir() {
            let folder = into.folder(Path::new(&name)).map_err(on_target)?;
            copy_tree(&source, &folder, cancel)?;
        } else if kind.is_symlink() {
            let leads_to = fs::read_link(&source).map_err(|error| on_disk(&source, error))?;
            let name = name.to_str().ok_or_else(|| SetupError::NotUnicode {
                path: source.clone(),
            })?;
            into.replace_link(name, &leads_to).map_err(on_target)?;
        } else {
            into.copy_file(&source, &name).map_err(on_target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_is_read_from_the_manifest_line() {
        let manifest =
            "\"manifest\"\n{\n  \"version\" \"2\"\n  \"require_tool_appid\" \"4183110\"\n}\n";
        assert_eq!(appid_in(manifest).as_deref(), Some("4183110"));
        assert_eq!(appid_in("\"manifest\"\n{\n}\n"), None);
        assert_eq!(appid_in("\"require_tool_appid\"\n"), None);
    }
}
