//! `tools` in the data folder can be a link a person made to a folder on another drive. An
//! operation follows that one link once and stays in the folder it found: once the link leads
//! elsewhere, or another folder has taken the found one's place, the operation goes no further.
//! Every other link on the way is refused.

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Error, files};
use crate::engine::state::DataFolder;

const TOOLS: &str = "tools";
const STORE: &str = ".mods";

/// The `tools` folder of a data folder, as one operation found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    data: PathBuf,
    /// The folder itself, on a way without links.
    place: PathBuf,
    /// Where the link leads, as it is written, when `tools` is one.
    link: Option<PathBuf>,
    /// `None` while there is no such folder yet.
    folder: Option<Held>,
}

/// An open folder keeps its inode number from a folder made after it was deleted.
#[derive(Debug, Clone)]
struct Held {
    _open: Arc<File>,
    identity: (u64, u64),
}

impl Held {
    fn new(folder: File) -> io::Result<Self> {
        let identity = identity(&folder)?;
        Ok(Self {
            _open: Arc::new(folder),
            identity,
        })
    }
}

impl PartialEq for Held {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}

impl Eq for Held {}

fn identity(folder: &File) -> io::Result<(u64, u64)> {
    let meta = folder.metadata()?;
    Ok((meta.dev(), meta.ino()))
}

impl Tools {
    /// Looks where `tools` is and writes nothing.
    ///
    /// # Errors
    /// A link that leads to no folder, or through a second link.
    pub fn find(data_folder: &Path) -> Result<Self, Error> {
        let given = data_folder.join(TOOLS);
        let link = link_at(&given)?;
        let (place, folder) = if let Some(target) = &link {
            let there = data_folder.join(target);
            let folder = files::directory(&there).map_err(|error| match error.kind() {
                ErrorKind::NotFound | ErrorKind::NotADirectory => Error::LostTools {
                    link: given,
                    target: there.clone(),
                },
                _ => error.into(),
            })?;
            // No part of the way is a link, which leaves only a `..` to tidy up.
            (fs::canonicalize(&there)?, Some(folder))
        } else {
            match files::directory(&given) {
                Ok(folder) => (given, Some(folder)),
                Err(error) if error.kind() == ErrorKind::NotFound => (given, None),
                Err(error) => return Err(error.into()),
            }
        };
        let tools = Self {
            data: data_folder.to_owned(),
            place,
            link,
            folder: folder.map(Held::new).transpose()?,
        };
        tools.check()?;
        Ok(tools)
    }

    /// As [`Self::find`], for an operation that writes: a link may lead neither to the game's files
    /// nor to anything else the data folder itself may not be.
    pub(in crate::engine) fn judged(data: &DataFolder) -> Result<Self, Error> {
        let tools = Self::find(data.path())?;
        if tools.link.is_some() && !data.may_lead_to(&tools.place) {
            return Err(Error::TakenTools(tools.place));
        }
        Ok(tools)
    }

    /// Makes the folder when there is none.
    pub(in crate::engine) fn made(mut self) -> Result<Self, Error> {
        self.check()?;
        if self.folder.is_none() {
            match fs::DirBuilder::new().create(&self.place) {
                Ok(()) => files::directory(&self.data)?.sync_all()?,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
            self.folder = Some(Held::new(files::directory(&self.place)?)?);
        }
        Ok(self)
    }

    /// Whether `tools` still leads to the folder this operation found.
    pub(in crate::engine) fn check(&self) -> Result<(), Error> {
        if link_at(&self.data.join(TOOLS))? != self.link {
            return Err(Error::MovedTools);
        }
        let Some(held) = &self.folder else {
            return Ok(());
        };
        match files::directory(&self.place) {
            Ok(folder) if identity(&folder)? == held.identity => Ok(()),
            Ok(_) => Err(Error::MovedTools),
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                Err(Error::MovedTools)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub(in crate::engine) fn data(&self) -> &Path {
        &self.data
    }

    pub(in crate::engine) fn path(&self) -> &Path {
        &self.place
    }

    pub(super) fn store(&self) -> PathBuf {
        self.place.join(STORE)
    }

    /// The place of a path that is spelled through the data folder's `tools`.
    pub(in crate::engine) fn resolve(&self, path: &Path) -> PathBuf {
        match path.strip_prefix(self.data.join(TOOLS)) {
            Ok(inside) if inside.as_os_str().is_empty() => self.place.clone(),
            Ok(inside) => self.place.join(inside),
            Err(_elsewhere) => path.to_owned(),
        }
    }
}

/// Where the link at `path` leads, or `None` when no link is there.
fn link_at(path: &Path) -> io::Result<Option<PathBuf>> {
    match fs::read_link(path) {
        Ok(target) => Ok(Some(target)),
        Err(error) if matches!(error.kind(), ErrorKind::InvalidInput | ErrorKind::NotFound) => {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
