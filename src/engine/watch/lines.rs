//! A file that grows, read as lines a person can read.

use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// What one read takes at a time.
const CHUNK: usize = 64 * 1024;
/// What is kept of a line; the rest of a longer one is passed over unread.
const LONGEST: usize = 8 * 1024;
const CUT: &str = "...";

const ESCAPE: u8 = 0x1b;
const BELL: u8 = 0x07;

/// What the file is, so that another file in its place is noticed: on Unix the device and inode,
/// on Windows the volume serial number and the file index.
#[cfg(unix)]
type Identity = (u64, u64);
#[cfg(windows)]
type Identity = same_file::Handle;

/// What a read of the file gives.
pub(super) enum Piece {
    /// The file is read from its start: the lines given before are no longer in it, or come again.
    Anew,
    Line(String),
}

#[derive(Debug)]
pub(super) struct Lines {
    path: PathBuf,
    /// The file read so far, by its identity, and the bytes of it read.
    file: Option<Identity>,
    offset: u64,
    /// The unfinished last line, up to [`LONGEST`] bytes.
    pending: Vec<u8>,
    cut: bool,
    unreadable: Option<ErrorKind>,
}

impl Lines {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            file: None,
            offset: 0,
            pending: Vec::new(),
            cut: false,
            unreadable: None,
        }
    }

    /// Hands each line that ended since the last read to `each`, and says whether the file grew.
    ///
    /// A file that is shorter than what was read, or another file in its place, is read again from
    /// its start, which [`Piece::Anew`] says before its lines come. What the file holds beyond its
    /// size at the start of the read is left for the next one, so that a file that grows fast
    /// cannot keep the caller here.
    pub(super) fn read(&mut self, mut each: impl FnMut(Piece)) -> bool {
        match self.read_new(&mut each) {
            Ok(grew) => {
                self.unreadable = None;
                grew
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.unreadable = None;
                false
            }
            Err(error) => {
                self.unreadable = Some(unreadable_kind(&self.path, &error));
                false
            }
        }
    }

    fn read_new(&mut self, each: &mut impl FnMut(Piece)) -> io::Result<bool> {
        let mut file = File::open(&self.path)?;
        let metadata = file.metadata()?;
        #[cfg(unix)]
        let id = identity(&metadata);
        #[cfg(windows)]
        let id = identity(&file)?;
        if self.file.as_ref() != Some(&id) || metadata.len() < self.offset {
            self.file = Some(id);
            self.offset = 0;
            self.pending.clear();
            self.cut = false;
            each(Piece::Anew);
        }
        let Some(mut left) = metadata.len().checked_sub(self.offset).filter(|&n| n > 0) else {
            return Ok(false);
        };
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buffer = vec![0; CHUNK];
        while left > 0 {
            let want = usize::try_from(left).map_or(CHUNK, |left| left.min(CHUNK));
            let got = match file.read(&mut buffer[..want]) {
                Ok(0) => break,
                Ok(got) => got,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            self.offset += got as u64;
            left = left.saturating_sub(got as u64);
            self.take(&buffer[..got], each);
        }
        Ok(true)
    }

    fn take(&mut self, mut bytes: &[u8], each: &mut impl FnMut(Piece)) {
        while let Some(end) = bytes.iter().position(|&byte| byte == b'\n') {
            self.keep(&bytes[..end]);
            each(Piece::Line(readable(&self.pending, self.cut)));
            self.pending.clear();
            self.cut = false;
            bytes = &bytes[end + 1..];
        }
        self.keep(bytes);
    }

    fn keep(&mut self, bytes: &[u8]) {
        let room = LONGEST.saturating_sub(self.pending.len());
        self.cut |= bytes.len() > room;
        self.pending
            .extend_from_slice(&bytes[..bytes.len().min(room)]);
    }

    /// Hands the unfinished last line to `each`, as when the file will not grow any more.
    pub(super) fn finish(&mut self, mut each: impl FnMut(Piece)) {
        if !self.pending.is_empty() || self.cut {
            each(Piece::Line(readable(&self.pending, self.cut)));
        }
        self.pending.clear();
        self.cut = false;
    }

    pub(super) fn unreadable(&self) -> Option<ErrorKind> {
        self.unreadable
    }
}

/// Windows refuses to open a folder with a permission error where Unix names the directory.
#[cfg(windows)]
fn unreadable_kind(path: &Path, error: &io::Error) -> ErrorKind {
    if error.kind() == ErrorKind::PermissionDenied && path.is_dir() {
        ErrorKind::IsADirectory
    } else {
        error.kind()
    }
}

#[cfg(not(windows))]
fn unreadable_kind(_path: &Path, error: &io::Error) -> ErrorKind {
    error.kind()
}

#[cfg(unix)]
fn identity(metadata: &std::fs::Metadata) -> Identity {
    (metadata.dev(), metadata.ino())
}

#[cfg(windows)]
fn identity(file: &File) -> io::Result<Identity> {
    same_file::Handle::from_file(file.try_clone()?)
}

/// The text of a line without terminal colours, other control codes and the line end, and with
/// bytes that are no UTF-8 shown as such.
pub(super) fn readable(line: &[u8], cut: bool) -> String {
    let mut kept = Vec::with_capacity(line.len());
    // Without the zeros of UTF-16, which stand inside its terminal colours too.
    let mut bytes = line.iter().copied().filter(|&byte| byte != 0);
    while let Some(byte) = bytes.next() {
        match byte {
            ESCAPE => skip_escape(&mut bytes),
            b'\t' => kept.push(byte),
            0..0x20 | 0x7f => {}
            _ => kept.push(byte),
        }
    }
    let mut text = String::from_utf8_lossy(&kept).into_owned();
    text.truncate(text.trim_end().len());
    if cut {
        text.push_str(CUT);
    }
    text
}

/// Passes over what follows an escape: a control sequence up to its final byte, an operating
/// system command up to its end, or one escape of its intermediates and final byte.
fn skip_escape(bytes: &mut impl Iterator<Item = u8>) {
    match bytes.next() {
        Some(b'[') => {
            for byte in bytes {
                if (0x40..=0x7e).contains(&byte) {
                    break;
                }
            }
        }
        Some(b']') => {
            let mut escaped = false;
            for byte in bytes {
                if byte == BELL || (escaped && byte == b'\\') {
                    break;
                }
                escaped = byte == ESCAPE;
            }
        }
        Some(0x20..=0x2f) => {
            for byte in bytes {
                if !(0x20..=0x2f).contains(&byte) {
                    break;
                }
            }
        }
        _ => {}
    }
}
