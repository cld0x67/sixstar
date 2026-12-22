//! `tools` in the data folder can be a link a person made to a folder on another drive; the way to
//! it may go through more links. An operation follows the whole way once and stays in the folder
//! it found: when any link of the way leads elsewhere by the next check, or another folder has
//! taken the found one's place, the operation goes no further.

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustix::io::Errno;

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
    /// A link that leads to no folder, leads in a loop, or leads to a file.
    pub fn find(data_folder: &Path) -> Result<Self, Error> {
        let given = data_folder.join(TOOLS);
        let link = link_at(&given)?;
        let (place, folder) = match &link {
            Some(target) => {
                let there = data_folder.join(target);
                let lost = || Error::LostTools {
                    link: given.clone(),
                    target: there.clone(),
                };
                let place = fs::canonicalize(&there).map_err(|error| {
                    if is_loop(&error) {
                        Error::Linked(given.clone())
                    } else if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
                    {
                        lost()
                    } else {
                        error.into()
                    }
                })?;
                let folder = files::directory(&place).map_err(|error| match error.kind() {
                    ErrorKind::NotFound | ErrorKind::NotADirectory => lost(),
                    _ => error.into(),
                })?;
                (place, Some(folder))
            }
            None => match files::directory(&given) {
                Ok(folder) => (given.clone(), Some(folder)),
                Err(error) if error.kind() == ErrorKind::NotFound => (given.clone(), None),
                Err(error) => return Err(error.into()),
            },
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

    /// Whether the way from `tools` still leads to the folder this operation found.
    pub(in crate::engine) fn check(&self) -> Result<(), Error> {
        let given = self.data.join(TOOLS);
        let Some(held) = &self.folder else {
            if link_at(&given)? != self.link {
                return Err(Error::MovedTools);
            }
            return Ok(());
        };
        let place = if self.link.is_some() {
            let target = link_at(&given)?.ok_or(Error::MovedTools)?;
            let there = self.data.join(target);
            fs::canonicalize(&there).map_err(|error| {
                if is_loop(&error)
                    || matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
                {
                    Error::MovedTools
                } else {
                    error.into()
                }
            })?
        } else {
            if link_at(&given)? != self.link {
                return Err(Error::MovedTools);
            }
            given
        };
        if place != self.place {
            return Err(Error::MovedTools);
        }
        let folder = files::directory(&place).map_err(|error| match Error::from(error) {
            Error::File(source)
                if matches!(
                    source.kind(),
                    ErrorKind::NotFound | ErrorKind::NotADirectory
                ) =>
            {
                Error::MovedTools
            }
            Error::Linked(_) => Error::MovedTools,
            other => other,
        })?;
        if identity(&folder)? != held.identity {
            return Err(Error::MovedTools);
        }
        Ok(())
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

fn is_loop(error: &io::Error) -> bool {
    Errno::from_io_error(error) == Some(Errno::LOOP)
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
