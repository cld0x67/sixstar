//! `tools` in the data folder can be a link or a junction a person made to a folder on another
//! drive. An operation follows it once and stays in the folder it found.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::{Error, files};
use crate::engine::state::{DataFolder, without_verbatim};

const TOOLS: &str = "tools";
const STORE: &str = ".mods-windows";
/// `ERROR_CANT_RESOLVE_FILENAME`: the links on the way lead in a circle.
const CIRCLE: i32 = 1921;

/// The `tools` folder of a data folder, as one operation found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    data: PathBuf,
    /// The folder itself, on a way without links. It need not be there yet.
    place: PathBuf,
}

impl Tools {
    /// Looks where `tools` is and writes nothing.
    ///
    /// # Errors
    /// A link that leads to no folder, leads in a loop, or leads to a file.
    pub fn find(data_folder: &Path) -> Result<Self, Error> {
        let given = data_folder.join(TOOLS);
        let place = match fs::symlink_metadata(&given) {
            Err(error) if error.kind() == ErrorKind::NotFound => given,
            found => {
                let found = found?;
                if found.is_symlink() {
                    followed(&given)?
                } else if found.is_dir() {
                    given
                } else {
                    return Err(Error::File(ErrorKind::NotADirectory.into()));
                }
            }
        };
        Ok(Self {
            data: data_folder.to_owned(),
            place,
        })
    }

    /// As [`Self::find`], for an operation that writes.
    pub(in crate::engine) fn judged(data: &DataFolder) -> Result<Self, Error> {
        Self::find(data.path())
    }

    /// Makes the folder when there is none.
    pub(in crate::engine) fn made(self) -> Result<Self, Error> {
        files::make_folder(&self.place)?;
        self.check()?;
        Ok(self)
    }

    /// Whether the way from `tools` still leads to the folder this operation found.
    pub(in crate::engine) fn check(&self) -> Result<(), Error> {
        match Self::find(&self.data) {
            Ok(now) if now == *self => Ok(()),
            Ok(_) | Err(Error::Linked(_) | Error::LostTools { .. }) => Err(Error::MovedTools),
            Err(error) => Err(error),
        }
    }

    pub(in crate::engine) fn data(&self) -> &Path {
        &self.data
    }

    pub(in crate::engine) fn path(&self) -> &Path {
        &self.place
    }

    pub(super) fn store(&self) -> PathBuf {
        if self.place.join(".mods").exists() {
            return self.place.join(".mods");
        }
        self.place.join(STORE)
    }
}

/// The folder a link at `tools` leads to in the end.
fn followed(link: &Path) -> Result<PathBuf, Error> {
    match fs::canonicalize(link) {
        Ok(place) if place.is_dir() => Ok(without_verbatim(place)),
        Err(error) if error.raw_os_error() == Some(CIRCLE) => Err(Error::Linked(link.to_owned())),
        Err(error) if !files::is_gone(&error) => Err(error.into()),
        Ok(_) | Err(_) => Err(Error::LostTools {
            link: link.to_owned(),
            target: without_verbatim(link.with_file_name(fs::read_link(link)?)),
        }),
    }
}
