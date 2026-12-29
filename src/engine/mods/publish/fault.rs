use std::cell::{Cell, RefCell};
use std::path::Path;
use std::{fs, io};

use rustix::fs::RenameFlags;
use rustix::io::Errno;

use super::super::transaction::fault::{FAIL, Step};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::engine) enum Point {
    /// A record has its name and still has the first link of the file it was written to.
    Noted,
    Pending,
    Detached,
    Reserved,
    Linked,
    Committed,
    Recovered,
    Undo,
    Payload,
    Restored,
    GamePrepared,
    GameMarked,
    GameWritten,
    GameDone,
}

impl Point {
    pub(in crate::engine) fn name(self) -> &'static str {
        match self {
            Self::Noted => "noted",
            Self::Pending => "pending",
            Self::Detached => "detached",
            Self::Reserved => "reserved",
            Self::Linked => "linked",
            Self::Committed => "committed",
            Self::Recovered => "recovered",
            Self::Undo => "undo",
            Self::Payload => "payload",
            Self::Restored => "restored",
            Self::GamePrepared => "game_prepared",
            Self::GameMarked => "game_marked",
            Self::GameWritten => "game_written",
            Self::GameDone => "game_done",
        }
    }
}

thread_local! {
    static DENIED: Cell<Option<(RenameFlags, Errno)>> = const { Cell::new(None) };
    static HITS: Cell<RenameFlags> = const { Cell::new(RenameFlags::empty()) };
    static ATTEMPTS: RefCell<Vec<RenameFlags>> = const { RefCell::new(Vec::new()) };
    static PLAIN: Cell<usize> = const { Cell::new(0) };
    static STOP: RefCell<String> = const { RefCell::new(String::new()) };
    static OCCUPY: Cell<bool> = const { Cell::new(false) };
    static REPLACE: Cell<Option<Replace>> = const { Cell::new(None) };
    static BROKEN: Cell<Option<Point>> = const { Cell::new(None) };
    static FULL: Cell<Option<Point>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::engine) enum Replace {
    BeforeCheck,
    BeforeRename,
}

pub(in crate::engine) fn reset() {
    BROKEN.set(None);
    DENIED.set(None);
    HITS.set(RenameFlags::empty());
    ATTEMPTS.with_borrow_mut(Vec::clear);
    PLAIN.set(0);
    STOP.with_borrow_mut(String::clear);
    OCCUPY.set(false);
    REPLACE.set(None);
    FULL.set(None);
}

pub(in crate::engine) fn deny(flags: RenameFlags, error: Errno) {
    reset();
    DENIED.set(Some((flags, error)));
}

pub(in crate::engine) fn fail_cleanup() {
    FAIL.set(Some(Step::Cleanup));
}

pub(in crate::engine) fn fail_removed() {
    FAIL.set(Some(Step::Removed));
}

pub(in crate::engine) fn occupy() {
    OCCUPY.set(true);
}

pub(in crate::engine) fn replace_at(when: Replace) {
    REPLACE.set(Some(when));
}

pub(super) fn replace(when: Replace, path: &Path) {
    if REPLACE.get() != Some(when) {
        return;
    }
    REPLACE.set(None);
    let aside = path.with_extension("aside");
    fs::rename(path, &aside).unwrap();
    fs::DirBuilder::new().create(path).unwrap();
    fs::write(path.join("keep"), b"unrelated").unwrap();
}

pub(super) fn before(path: &Path) {
    if OCCUPY.take() {
        fs::DirBuilder::new().create(path).unwrap();
        fs::write(path.join("keep"), b"unrelated").unwrap();
    }
}

pub(in crate::engine::mods) fn attempt(flag: RenameFlags) -> Result<(), Errno> {
    if let Some((flags, error)) = DENIED.get() {
        ATTEMPTS.with_borrow_mut(|calls| calls.push(flag));
        if flags.contains(flag) {
            HITS.set(HITS.get() | flag);
            return Err(error);
        }
    }
    Ok(())
}

pub(in crate::engine) fn hits() -> RenameFlags {
    HITS.replace(RenameFlags::empty())
}

pub(in crate::engine) fn attempts() -> Vec<RenameFlags> {
    ATTEMPTS.take()
}

pub(super) fn plain() {
    PLAIN.set(PLAIN.get() + 1);
}

pub(in crate::engine) fn plain_hits() -> usize {
    PLAIN.take()
}

pub(in crate::engine) fn stop_at(name: String) {
    STOP.set(name);
}

pub(in crate::engine) fn fail_at(point: Point) {
    BROKEN.set(Some(point));
}

pub(in crate::engine) fn fail_full_at(point: Point) {
    FULL.set(Some(point));
}

/// The point of [`fail_at`] that no call has reached yet.
pub(in crate::engine) fn unreached() -> Option<Point> {
    BROKEN.get()
}

/// Ends the child process when it reaches the step or point called `name`.
pub(in crate::engine::mods) fn stop(name: &str) {
    if STOP.with_borrow(|stop| stop == name) {
        #[expect(clippy::exit, reason = "the child must not run cleanup destructors")]
        std::process::exit(73);
    }
}

pub(in crate::engine::mods) fn point(point: Point) -> io::Result<()> {
    stop(point.name());
    if FULL.get() == Some(point) {
        FULL.set(None);
        return Err(io::ErrorKind::StorageFull.into());
    }
    if BROKEN.get() == Some(point) {
        BROKEN.set(None);
        return Err(Errno::IO.into());
    }
    Ok(())
}
