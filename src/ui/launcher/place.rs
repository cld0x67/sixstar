//! Saving a file at a place the person chose or typed, and the question about another file that
//! lies there.

use std::io;
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::SystemTime;

use super::{Message, Worker, deliver};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::saves::{FileSeen, save_file};
use crate::engine::state::resolve;
use crate::ui::screen::ReplaceQuestion;
use crate::ui::words;

#[cfg(not(any(target_os = "linux", windows)))]
use free_names::{FileSeen, save_file};

/// What is saved, by the number its page counts it under.
pub(super) enum Saving {
    Settings { number: u64, bytes: Vec<u8> },
    Report { number: u64, zip: Vec<u8> },
}

/// Which file at the place the person agreed to lose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Agreed {
    /// None: nobody asked about one.
    #[default]
    Nothing,
    /// The one the desktop's window asked about, which opened at this moment.
    InWindow(SystemTime),
    /// The one SixStar itself asked about.
    File(FileSeen),
}

impl Agreed {
    /// That file, as it was then.
    pub(super) fn file(self, path: &Path) -> Option<FileSeen> {
        match self {
            Self::Nothing => None,
            Self::InWindow(opened) => FileSeen::since_before(path, opened),
            Self::File(file) => Some(file),
        }
    }
}

/// A save that waits for the person's answer about the file that lies at its place.
pub(super) struct Replacing {
    saving: Saving,
    path: PathBuf,
    file: FileSeen,
}

impl Worker {
    /// A typed path: `~` is this computer's home, and an absolute path with `..` is the path it
    /// leads to, as the Folders page takes one.
    pub(super) fn typed_path(&self, text: &str) -> PathBuf {
        let mut path = PathBuf::from(text);
        if let Some(home) = &self.parts.home {
            if let Some(rest) = text.strip_prefix("~/") {
                path = home.join(rest);
            } else if text == "~" {
                path.clone_from(home);
            }
        }
        if path.is_absolute()
            && path
                .components()
                .any(|part| matches!(part, Component::ParentDir))
        {
            path = resolve(&path);
        }
        path
    }

    /// As [`Self::typed_path`]; `None` for one that is not whole, which would lead to wherever the
    /// launcher was started.
    pub(super) fn typed_full_path(&self, text: &str) -> Option<PathBuf> {
        let path = self.typed_path(text);
        path.is_absolute().then_some(path)
    }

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
                    Saving::Settings { bytes, .. } => bytes,
                    Saving::Report { zip, .. } => zip,
                };
                let message = match save_file(&path, bytes, agreed.file(&path).as_ref()) {
                    Ok(None) => ended(&saving, Ok(path)),
                    Ok(Some(file)) => Message::Replace(Box::new(Replacing { saving, path, file })),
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
        let Some(Replacing { saving, path, file }) = self.replacing.pop_front() else {
            return;
        };
        self.screen.replacing = None;
        match saving {
            Saving::Settings { number, bytes } if is_agreed => {
                self.save_export(number, bytes, path, Agreed::File(file));
            }
            Saving::Settings { number, .. } => self.export_given_up(number),
            Saving::Report { number, zip } if is_agreed => {
                self.save_report(number, zip, path, Agreed::File(file));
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
        Saving::Settings { number, .. } => Message::Exported(*number, result),
        Saving::Report { number, .. } => Message::ReportSaved(*number, result),
    }
}

/// macOS has no saves engine: a save there alone asks about a file that came behind the window
/// and replaces, through a file beside it, the file the person agreed to lose.
#[cfg(not(any(target_os = "linux", windows)))]
mod free_names {
    use std::fs::{self, File};
    use std::io::{self, Write as _};
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    /// One file as it lay at a look: another at its path, or written to, differs.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(in crate::ui::launcher) struct FileSeen(SystemTime);

    impl FileSeen {
        fn of(meta: &fs::Metadata) -> Option<Self> {
            meta.is_file().then(|| Some(Self(meta.modified().ok()?)))?
        }

        /// The file at `destination` unchanged since before `moment`: the window to save in,
        /// opened then, has seen it.
        pub(super) fn since_before(destination: &Path, moment: SystemTime) -> Option<Self> {
            let seen = Self::of(&fs::metadata(destination).ok()?)?;
            (moment.duration_since(seen.0).ok()? > Duration::from_secs(2)).then_some(seen)
        }
    }

    /// Writes `bytes` whole to `destination`; `Some` is a file there the person did not agree to
    /// lose, which stays, and `None` saved it.
    pub(super) fn save_file(
        destination: &Path,
        bytes: &[u8],
        agreed: Option<&FileSeen>,
    ) -> io::Result<Option<FileSeen>> {
        match fs::symlink_metadata(destination) {
            Ok(meta) if !meta.is_file() => {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
            }
            Ok(_) => {
                let seen = FileSeen::of(&fs::metadata(destination)?)
                    .ok_or_else(|| io::Error::other("no file time"))?;
                if agreed != Some(&seen) {
                    return Ok(Some(seen));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let temporary = destination.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = File::create_new(&temporary)?;
        let filled = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        let saved = filled.and_then(|()| fs::rename(&temporary, destination));
        drop(fs::remove_file(&temporary));
        saved.map(|()| None)
    }
}
