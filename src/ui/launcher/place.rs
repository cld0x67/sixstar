//! Saving a file at a place the person chose: a new file is made there at once, and one that lies
//! there is replaced only once the person agreed to lose that very file.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::SystemTime;

use super::{Message, Worker, deliver};
use crate::ui::screen::ReplaceQuestion;
use crate::ui::words;

static TEMP: AtomicU64 = AtomicU64::new(0);

/// What is saved, by the number its page counts it under.
pub(super) enum Saving {
    #[cfg(any(target_os = "linux", windows))]
    Settings {
        number: u64,
        bytes: Vec<u8>,
    },
    Report {
        number: u64,
        zip: Vec<u8>,
    },
}

/// Which file at the place the person agreed to lose.
pub(super) enum Agreed {
    /// None: they typed the path.
    Nothing,
    /// The one that lies there now: the desktop's own window asked them just before.
    WhatLiesThere,
    This(Standing),
}

/// A save that waits for the person's answer about the file that lies at its place.
pub(super) struct Replacing {
    saving: Saving,
    path: PathBuf,
    standing: Standing,
}

/// What tells a file from another one that takes its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Standing {
    #[cfg(unix)]
    id: (u64, u64),
    length: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
}

/// How a save ended that no error stopped.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Written {
    Whole,
    /// This file lies there, which the person did not agree to lose. Nothing was written.
    Asks(Standing),
}

impl Standing {
    /// What lies at `path` now, a link as itself.
    fn at(path: &Path) -> io::Result<Option<Self>> {
        match fs::symlink_metadata(path) {
            Ok(found) => Ok(Some(Self::of(&found))),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn of(found: &Metadata) -> Self {
        Self {
            #[cfg(unix)]
            id: {
                use std::os::unix::fs::MetadataExt as _;
                (found.dev(), found.ino())
            },
            length: found.len(),
            modified: found.modified().ok(),
            created: found.created().ok(),
        }
    }
}

impl Worker {
    /// Writes what `saving` holds to `path` beside the window. Its answer comes as the message of
    /// its page, or as [`Message::Replace`] when another file lies there.
    ///
    /// # Errors
    ///
    /// Why no thread for it began.
    pub(super) fn save_beside(
        &self,
        saving: Saving,
        path: PathBuf,
        agreed: Agreed,
    ) -> io::Result<()> {
        let sender = self.sender.clone();
        thread::Builder::new()
            .name("save a file".to_owned())
            .spawn(move || {
                let bytes = match &saving {
                    #[cfg(any(target_os = "linux", windows))]
                    Saving::Settings { bytes, .. } => bytes,
                    Saving::Report { zip, .. } => zip,
                };
                let written = write_whole(&path, bytes, agreed);
                let message = match written {
                    Ok(Written::Asks(standing)) => Message::Replace(Box::new(Replacing {
                        saving,
                        path,
                        standing,
                    })),
                    Ok(Written::Whole) => ended(&saving, Ok(path)),
                    Err(error) => ended(&saving, Err(error)),
                };
                deliver(&sender, message);
            })
            .map(drop)
    }

    /// Asks whether to replace the file that lies where `replacing` goes, after any question before
    /// it.
    pub(super) fn ask_to_replace(&mut self, replacing: Replacing) {
        self.replacing.push_back(replacing);
        self.show_replacing();
    }

    /// The answer to the question of this number: the save goes on, or ends and changes nothing.
    pub(super) fn answer_replacing(&mut self, number: i32, is_agreed: bool) {
        let is_asked = |question: &ReplaceQuestion| question.number == number;
        if !self.screen.replacing.as_ref().is_some_and(is_asked) {
            return;
        }
        let Some(replacing) = self.replacing.pop_front() else {
            return;
        };
        self.screen.replacing = None;
        let Replacing {
            saving,
            path,
            standing,
        } = replacing;
        match saving {
            #[cfg(any(target_os = "linux", windows))]
            Saving::Settings { number, bytes } if is_agreed => {
                self.save_export(number, bytes, path, Agreed::This(standing));
            }
            #[cfg(any(target_os = "linux", windows))]
            Saving::Settings { number, .. } => self.export_given_up(number),
            Saving::Report { number, zip } if is_agreed => {
                self.save_report(number, zip, path, Agreed::This(standing));
            }
            Saving::Report { number, .. } => self.report_given_up(number),
        }
        self.show_replacing();
    }

    /// Puts the question about the first save that waits on the screen, unless it stands there.
    fn show_replacing(&mut self) {
        if self.screen.replacing.is_some() {
            return;
        }
        let Some(replacing) = self.replacing.front() else {
            return;
        };
        self.replace_asks = self.replace_asks.checked_add(1).unwrap_or(1);
        let (title, text) = words::replace_question(&replacing.path, self.parts.home.as_deref());
        self.screen.replacing = Some(ReplaceQuestion {
            number: self.replace_asks,
            title,
            text,
        });
    }
}

/// The message that tells its page how a save ended.
fn ended(saving: &Saving, result: io::Result<PathBuf>) -> Message {
    match saving {
        #[cfg(any(target_os = "linux", windows))]
        Saving::Settings { number, .. } => Message::Exported(*number, result),
        Saving::Report { number, .. } => Message::ReportSaved(*number, result),
    }
}

/// Writes `bytes` whole to `path`, through a new file beside it and one rename, so that a kill or a
/// full disk leaves either the old file or the whole new one. Another file than the one in
/// `agreed` that lies there, or comes there meanwhile, stays.
fn write_whole(path: &Path, bytes: &[u8], agreed: Agreed) -> io::Result<Written> {
    if path.file_name().is_none() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "it has no file name",
        ));
    }
    let parent = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if path.is_dir() {
        return Err(io::Error::new(ErrorKind::IsADirectory, "it is a folder"));
    }
    let agreed = match agreed {
        Agreed::Nothing => None,
        Agreed::WhatLiesThere => Standing::at(path)?,
        Agreed::This(standing) => Some(standing),
    };
    // Asked before the work too, so that a question costs none.
    if let Some(standing) = Standing::at(path)?
        && agreed.as_ref() != Some(&standing)
    {
        return Ok(Written::Asks(standing));
    }
    let sequence = TEMP.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".sixstar-export-{}-{sequence}.tmp",
        std::process::id()
    ));
    let written = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        put_in_place(&temporary, path, agreed.as_ref())
    })();
    // The file is in its place whole by now. A folder that cannot be opened or flushed, as one
    // the person may write to and not read, takes nothing from that.
    #[cfg(target_os = "linux")]
    if matches!(written, Ok(Written::Whole))
        && let Ok(folder) = File::open(parent)
    {
        drop(folder.sync_all());
    }
    if !matches!(written, Ok(Written::Whole)) {
        drop(fs::remove_file(&temporary));
    }
    written
}

/// Moves the file at `temporary` to `path`, over the file in `agreed` alone.
fn put_in_place(temporary: &Path, path: &Path, agreed: Option<&Standing>) -> io::Result<Written> {
    match Standing::at(path)? {
        Some(standing) if agreed == Some(&standing) => {
            rename(temporary, path)?;
            return Ok(Written::Whole);
        }
        Some(standing) => return Ok(Written::Asks(standing)),
        None => {}
    }
    // An empty file takes the free place first, which fails when another program was faster: not
    // every drive has a rename that does.
    let empty = match File::create_new(path) {
        Ok(place) => Standing::of(&place.metadata()?),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            let standing = Standing::at(path)?.ok_or(error)?;
            return Ok(Written::Asks(standing));
        }
        Err(error) => return Err(error),
    };
    let moved = rename(temporary, path);
    if moved.is_err() && Standing::at(path)?.as_ref() == Some(&empty) {
        drop(fs::remove_file(path));
    }
    moved.map(|()| Written::Whole)
}

/// A virus scanner opens a file just made, and Windows replaces none that it holds.
#[cfg(windows)]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    crate::engine::saves::while_in_use(to, || fs::rename(from, to))
}

#[cfg(not(windows))]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::{Standing, Written, fs, put_in_place};

    /// A file that comes to the place while the save is written, after the first look at it, stays.
    #[test]
    fn a_file_that_came_during_the_save_stays() {
        let folder = tempfile::tempdir().expect("a folder");
        let [temporary, place] = ["new.tmp", "report.zip"].map(|name| folder.path().join(name));
        fs::write(&temporary, "the report").expect("the new file");
        fs::write(&place, "the first").expect("a file");
        let first = Standing::at(&place).expect("a look");
        fs::write(&place, "one that came since").expect("another file");
        for agreed in [None, first] {
            let put = put_in_place(&temporary, &place, agreed.as_ref()).expect("no error");
            assert!(matches!(put, Written::Asks(_)), "{put:?}");
            assert_eq!(
                fs::read_to_string(&place).expect("the file"),
                "one that came since"
            );
        }
        fs::remove_file(&place).expect("a free place");
        let put = put_in_place(&temporary, &place, None).expect("no error");
        assert_eq!(put, Written::Whole);
        assert_eq!(fs::read_to_string(&place).expect("the file"), "the report");
    }
}
