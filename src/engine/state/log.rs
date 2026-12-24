//! One log file per game start, and only the newest twenty stay.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::DataFolder;

pub(super) const FOLDER: &str = "logs";
// A chosen data folder can hold a `logs` folder of the person, and only names of this launcher may
// be deleted there.
const PREFIX: &str = "sixstar-run-";
const SUFFIX: &str = ".log";
const KEEP: usize = 20;

/// The log of one game start. Writes append to the file, and the file stays while it is open.
#[derive(Debug)]
pub struct RunLog {
    file: File,
    path: PathBuf,
    cleanup_error: Option<LogError>,
}

impl RunLog {
    /// Starts a new log in the judged data folder and deletes the oldest logs beyond the newest
    /// twenty.
    ///
    /// Anything can lie in the log folder of a chosen data folder, so whatever has the next name
    /// already is stepped around, and after the highest number there is the numbers start again at
    /// zero.
    pub fn create(data_folder: &DataFolder) -> Result<Self, LogError> {
        let folder = data_folder.path().join(FOLDER);
        fs::create_dir_all(&folder).map_err(|source| LogError::Folder {
            path: folder.clone(),
            source,
        })?;
        let previous = previous_logs(&folder)?;
        let mut number = previous
            .iter()
            .map(|(number, _)| *number)
            .max()
            .unwrap_or(0);
        let (path, file) = loop {
            number = number.wrapping_add(1);
            let path = folder.join(format!("{PREFIX}{number:06}{SUFFIX}"));
            let mut options = OpenOptions::new();
            options.append(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            match options.open(&path) {
                Ok(file) => break (path, file),
                Err(error) if super::name_is_taken(&path, &error) => {}
                Err(source) => return Err(LogError::File { path, source }),
            }
        };
        Ok(Self {
            file,
            path,
            cleanup_error: trim(previous, number),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Why an older log beyond the newest twenty is still there; this log is in use all the same.
    pub fn cleanup_error(&self) -> Option<&LogError> {
        self.cleanup_error.as_ref()
    }
}

/// The text of the log at `path`, or its last part where it is longer than `shown` bytes: from the
/// first line that starts in that part, or all of it where no line starts there. A cut first line
/// goes; the window's log view and a report's log tails both take their end this way.
pub fn log_tail(path: &Path, shown: u64) -> io::Result<String> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let skipped = length.saturating_sub(shown);
    // With the byte before the part shown, which says whether a line starts right at that part.
    let from = skipped.saturating_sub(1);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.take(shown + (skipped - from))
        .read_to_end(&mut bytes)?;
    // Up to the first line end, a line cut off, unless nothing follows that end: then the part
    // shown, without the byte before it.
    if skipped > 0 {
        let first_line = bytes
            .iter()
            .position(|&byte| byte == b'\n')
            .filter(|&at| at + 1 < bytes.len())
            .map_or(1, |at| at + 1);
        bytes.drain(..first_line);
    }
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
}

/// A run log left by an earlier start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastRun {
    pub path: PathBuf,
    /// When the log was made, which is when the run started; where the file system keeps no such
    /// time, when the run last wrote to it.
    pub started: SystemTime,
}

/// Every run log in the data folder, the newest first. A data folder without a log folder has
/// none, and a log that went away meanwhile is left out.
pub fn past_runs(data_folder: &Path) -> Result<Vec<PastRun>, LogError> {
    let folder = data_folder.join(FOLDER);
    let logs = match previous_logs(&folder) {
        Err(LogError::Folder { source, .. }) if source.kind() == ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        logs => logs?,
    };
    let mut runs = Vec::with_capacity(logs.len());
    for (number, path) in logs {
        let started = fs::metadata(&path)
            .and_then(|metadata| metadata.created().or_else(|_| metadata.modified()));
        match started {
            Ok(started) => runs.push((started, number, path)),
            Err(source) if source.kind() == ErrorKind::NotFound => {}
            Err(source) => return Err(LogError::File { path, source }),
        }
    }
    runs.sort_unstable_by(|one, other| other.cmp(one));
    Ok(runs
        .into_iter()
        .map(|(started, _, path)| PastRun { path, started })
        .collect())
}

/// Deletes the oldest logs so that twenty stay with the new one, and gives the first failure.
/// Numbers above the new one are from before the numbers started again, hence the oldest.
fn trim(mut previous: Vec<(u64, PathBuf)>, new: u64) -> Option<LogError> {
    previous.sort_by_key(|(number, _)| (*number < new, *number));
    let excess = previous.len().saturating_sub(KEEP - 1);
    let mut first_failure = None;
    for (_, path) in previous.into_iter().take(excess) {
        match fs::remove_file(&path) {
            Err(source) if source.kind() != ErrorKind::NotFound => {
                first_failure.get_or_insert(LogError::Remove { path, source });
            }
            Ok(()) | Err(_) => {}
        }
    }
    first_failure
}

impl Write for RunLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Every run log in the folder, by its number.
#[expect(
    clippy::filetype_is_file,
    reason = "only a regular file can be a run log; a directory, link or device with a log name is not ours to delete"
)]
fn previous_logs(folder: &Path) -> Result<Vec<(u64, PathBuf)>, LogError> {
    let entries = fs::read_dir(folder).map_err(|source| LogError::Folder {
        path: folder.to_owned(),
        source,
    })?;
    let mut logs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| LogError::Folder {
            path: folder.to_owned(),
            source,
        })?;
        let kind = entry.file_type().map_err(|source| LogError::Folder {
            path: folder.to_owned(),
            source,
        })?;
        if kind.is_file()
            && let Some(number) = number_in(&entry.file_name())
        {
            logs.push((number, entry.path()));
        }
    }
    Ok(logs)
}

fn number_in(name: &OsStr) -> Option<u64> {
    let name = name.to_str()?;
    let digits = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Why a run log cannot be started. The window shows the sentence.
#[derive(Debug, thiserror::Error)]
pub enum LogError {
    #[error("cannot use the log folder {}: {source}", path.display())]
    Folder { path: PathBuf, source: io::Error },
    #[error("cannot start the run log {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    #[error("cannot delete the old run log {}: {source}", path.display())]
    Remove { path: PathBuf, source: io::Error },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_log_that_cannot_be_deleted_is_named_and_one_already_gone_is_not() {
        let program = std::env::current_exe().expect("this test program");
        let gone = program.with_file_name(format!("sixstar-no-such-log-{}", std::process::id()));
        let mut logs: Vec<(u64, PathBuf)> = (1..=20).map(|number| (number, gone.clone())).collect();
        assert!(trim(logs.clone(), 21).is_none());

        // A folder cannot be removed as a file, whoever runs the test.
        let folder = program
            .parent()
            .expect("the test program's folder")
            .to_owned();
        logs.push((0, folder.clone()));
        let error = trim(logs, 21);
        assert!(
            matches!(&error, Some(LogError::Remove { path, .. }) if path == &folder),
            "{error:?}"
        );
    }
}
