//! The system's recycle bin: a move into it that never deletes, and the way back.

#[cfg(target_os = "linux")]
pub(super) use linux::{put_back, recycle, room};
#[cfg(windows)]
pub(super) use windows::{put_back, recycle, room};

/// The home trash of freedesktop.org's trash specification, version 1.0.
#[cfg(target_os = "linux")]
mod linux {
    use std::fs::{self, DirBuilder, OpenOptions};
    use std::io::{self, Write as _};
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use reqwest::Url;
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    use crate::engine::move_in::Homes;
    use crate::engine::saves;

    /// How many bytes the trash takes of what lies at `path`: none from another file system,
    /// which a rename does not reach.
    pub(in super::super) fn room(homes: &Homes, path: &Path) -> u64 {
        let trash = fs::metadata(homes.data.join("Trash")).or_else(|_| fs::metadata(&homes.data));
        match (trash, fs::symlink_metadata(path)) {
            (Ok(trash), Ok(item)) if trash.is_dir() && trash.dev() == item.dev() => u64::MAX,
            _ => 0,
        }
    }

    /// Moves `path` into the trash and answers where it lies there.
    pub(in super::super) fn recycle(homes: &Homes, path: &Path) -> io::Result<PathBuf> {
        let trash = homes.data.join("Trash");
        for folder in ["files", "info"] {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(trash.join(folder))?;
        }
        let url = Url::from_file_path(path).map_err(|()| io::ErrorKind::InvalidInput)?;
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let date = saves::date(seconds)
            .trim_end_matches(" UTC")
            .replace(' ', "T");
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={date}\n", url.path());
        let mut number = 0_u32;
        loop {
            let mut name = path
                .file_name()
                .ok_or(io::ErrorKind::InvalidInput)?
                .to_owned();
            if number > 0 {
                name.push(format!(".{number}"));
            }
            number += 1;
            let place = trash.join("files").join(&name);
            let info = info_of(&place);
            // The new info file claims the name: it comes first.
            let claimed = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&info);
            let mut file = match claimed {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            };
            let moved = file
                .write_all(text.as_bytes())
                .and_then(|()| file.sync_all())
                .and_then(|()| move_new(path, &place));
            match moved {
                Ok(()) => return Ok(place),
                Err(error) => {
                    drop(fs::remove_file(&info));
                    if error.kind() != io::ErrorKind::AlreadyExists {
                        return Err(error);
                    }
                }
            }
        }
    }

    /// Takes what lies at `place` in the trash back to `path`, where nothing may lie.
    pub(in super::super) fn put_back(place: &Path, path: &Path) -> io::Result<()> {
        move_new(place, path)?;
        drop(fs::remove_file(info_of(place)));
        Ok(())
    }

    fn move_new(from: &Path, to: &Path) -> io::Result<()> {
        Ok(renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?)
    }

    /// The info file of what lies at `place`: `info/<name>.trashinfo` beside `files/<name>`.
    fn info_of(place: &Path) -> PathBuf {
        let trash = place.ancestors().nth(2).unwrap_or(place);
        let mut name = place.file_name().unwrap_or_default().to_owned();
        name.push(".trashinfo");
        trash.join("info").join(name)
    }
}

#[cfg(windows)]
mod windows {
    use std::path::{Path, PathBuf};
    use std::{fs, io};

    use crate::engine::move_in::Homes;
    use crate::windows;

    /// How many bytes the Recycle Bin takes of what lies at `path`.
    pub(in super::super) fn room(_homes: &Homes, path: &Path) -> u64 {
        windows::recycle_room(path)
    }

    /// Moves `path` into the Recycle Bin and answers where it lies there.
    pub(in super::super) fn recycle(_homes: &Homes, path: &Path) -> io::Result<PathBuf> {
        windows::recycle(path)
    }

    /// Takes what lies at `place` in the Recycle Bin back to `path`, where nothing may lie.
    pub(in super::super) fn put_back(place: &Path, path: &Path) -> io::Result<()> {
        windows::move_new(place, path)?;
        // The bin keeps a note `$I...` about each item `$R...`; without its item it says nothing.
        if let Some(name) = place.file_name().and_then(|name| name.to_str())
            && let Some(rest) = name.strip_prefix("$R")
        {
            drop(fs::remove_file(place.with_file_name(format!("$I{rest}"))));
        }
        Ok(())
    }
}
