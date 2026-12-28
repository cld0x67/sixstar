//! Counts the parts of a data folder as `du`'s byte count does.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

use crate::engine::fetch::{self, Cancel};

use super::below::{Below, is_link, reach, vanished};
use super::prepared::{Own, is_switching};
use super::usage::{self, BuildFolder, Layout};
use super::{BuildSize, Context, Error, Measured, Part, PartSize, Progress};
use super::{CACHE, GAME, LOGS, PREFIX, TOOLS, UMU};

/// The least time between two reports. Each one is a message in the launcher's queue and a screen
/// to draw, and a click waits behind them all, so however fast entries are counted does not decide
/// how many there are.
const REPORT_EVERY: Duration = Duration::from_millis(100);

/// A file's identity on its drive, for counting a file with two names once.
pub(super) type Identity = (u64, u64);

/// The record a complete version carries beside its files folder, as the fetch part writes it.
pub(super) const RECORD_FILE: &str = "record.json";
/// The folder a version keeps its files in, beside its record.
pub(super) const FILES_FOLDER: &str = "files";

/// What a folder below a package's or a maker's folder is, by its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VersionKind {
    /// Its record reads: SixStar unpacked it, whole.
    Recorded,
    /// It has a files folder and no record file. A download gives a version its record before its
    /// name, so nothing says that SixStar made this one: a Proton unpacked by hand looks the same.
    /// Only where a download unpacks is it one that was cut off.
    Unrecorded,
    /// A record file is there but cannot be read: damaged, or written by a newer SixStar.
    Unknown,
    /// It has neither a record file nor a files folder: not a version.
    NotAVersion,
}

/// What `folder` is by its record.
pub(super) fn version_kind(folder: &Path) -> VersionKind {
    match fs::symlink_metadata(folder.join(RECORD_FILE)) {
        Ok(_) => {
            if fetch::record::read(folder).is_some() {
                VersionKind::Recorded
            } else {
                VersionKind::Unknown
            }
        }
        Err(error) if vanished(&error) => match fs::symlink_metadata(folder.join(FILES_FOLDER)) {
            Ok(meta) if meta.is_dir() => VersionKind::Unrecorded,
            Err(error) if !vanished(&error) => VersionKind::Unknown,
            Ok(_) | Err(_) => VersionKind::NotAVersion,
        },
        Err(_unreadable) => VersionKind::Unknown,
    }
}

/// The identity of the entry at `path`, when the system tells it.
#[cfg_attr(
    not(windows),
    expect(
        clippy::unnecessary_wraps,
        reason = "Windows may fail to open a file for its identity"
    )
)]
pub(super) fn identity_of(path: &Path, meta: &Metadata) -> Option<Identity> {
    #[cfg(unix)]
    {
        let _ = path;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        let _ = meta;
        crate::engine::find::identity(path).ok()
    }
}

#[cfg_attr(
    not(windows),
    expect(
        dead_code,
        reason = "only Windows may fail to open a file for its identity"
    )
)]
enum Found {
    Known(Identity),
    Unknown,
    Gone,
}

#[cfg(unix)]
fn regular_identity(_path: &Path, meta: &Metadata) -> Found {
    Found::Known((meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn regular_identity(path: &Path, _meta: &Metadata) -> Found {
    match crate::engine::find::identity(path) {
        Ok(identity) => Found::Known(identity),
        Err(error) if vanished(&error) => Found::Gone,
        Err(_) => Found::Unknown,
    }
}

/// The bytes an entry adds to a count, `0` when it is the second name of a file already counted,
/// and `None` when it vanished. Folders add none.
fn counted_bytes(seen: &mut HashSet<Identity>, path: &Path, meta: &Metadata) -> Option<u64> {
    if !is_link(meta) && meta.is_dir() {
        return Some(0);
    }
    if is_link(meta) {
        return Some(meta.len());
    }
    if meta.is_file() {
        match regular_identity(path, meta) {
            Found::Known(identity) => {
                if !seen.insert(identity) {
                    return Some(0);
                }
            }
            Found::Unknown => {}
            Found::Gone => return None,
        }
    }
    Some(meta.len())
}

/// The bytes below `path` as `du`'s byte count gives them, links not followed, a file with two
/// names counted once, and nothing when `path` is missing.
pub(super) fn bytes_below(path: &Path, cancel: Option<&Cancel>) -> Result<u64, Error> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if vanished(&error) => return Ok(0),
        Err(source) => {
            return Err(Error::File {
                path: path.to_owned(),
                source,
            });
        }
    };
    if is_link(&meta) || !meta.is_dir() {
        return Ok(meta.len());
    }
    let mut seen = HashSet::new();
    let mut total = 0_u64;
    let mut stack = vec![path.to_owned()];
    while let Some(folder) = stack.pop() {
        check_cancel(cancel)?;
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if vanished(&error) => continue,
            Err(source) => {
                return Err(Error::File {
                    path: folder,
                    source,
                });
            }
        };
        for entry in entries {
            check_cancel(cancel)?;
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if vanished(&error) => continue,
                Err(source) => {
                    return Err(Error::File {
                        path: folder,
                        source,
                    });
                }
            };
            let child = entry.path();
            let meta = match fs::symlink_metadata(&child) {
                Ok(meta) => meta,
                Err(error) if vanished(&error) => continue,
                Err(source) => {
                    return Err(Error::File {
                        path: child,
                        source,
                    });
                }
            };
            if !is_link(&meta) && meta.is_dir() {
                stack.push(child);
                continue;
            }
            if let Some(bytes) = counted_bytes(&mut seen, &child, &meta) {
                total = total.saturating_add(bytes);
            }
        }
    }
    Ok(total)
}

fn check_cancel(cancel: Option<&Cancel>) -> Result<(), Error> {
    if cancel.is_some_and(Cancel::is_cancelled) {
        return Err(Error::Cancelled);
    }
    Ok(())
}

/// Counts the parts of `folder`.
pub(super) fn measure(
    folder: &Path,
    context: &Context<'_>,
    cancel: &Cancel,
    report: &mut dyn FnMut(Progress),
) -> Result<Measured, Error> {
    measure_every(REPORT_EVERY, folder, context, cancel, report)
}

/// The same with `every` as the least time between two reports.
fn measure_every(
    every: Duration,
    folder: &Path,
    context: &Context<'_>,
    cancel: &Cancel,
    report: &mut dyn FnMut(Progress),
) -> Result<Measured, Error> {
    let layout = match usage::layout(context, folder) {
        Ok(layout) => layout,
        Err(_unknown) => Layout::unknown(),
    };
    let sizes = {
        let mut scan = Scan {
            folder,
            layout: &layout,
            cancel,
            report,
            sizes: [0; 6],
            seen: HashSet::new(),
            every,
            reported_at: Instant::now(),
            untold: [false; 6],
            told: 0,
        };
        scan.run()?
    };
    let total = Part::ALL
        .iter()
        .map(|&p| sizes[slot(p)])
        .fold(0, u64::saturating_add);
    let mut parts: Vec<PartSize> = Part::ALL
        .iter()
        .map(|&part| PartSize {
            part,
            bytes: sizes[slot(part)],
            builds: Vec::new(),
        })
        .collect();
    let mut builds = Vec::new();
    for row in &layout.installed {
        let relative = Path::new(TOOLS).join(&row.folder).join(&row.slot);
        let bytes = match reach(folder, &relative) {
            Below::Folder(path) => bytes_below(&path, Some(cancel))?,
            Below::Unreadable { path, source } => return Err(Error::File { path, source }),
            Below::Missing | Below::Refused { .. } => 0,
        };
        builds.push(BuildSize {
            id: row.id.clone(),
            name: row.name.clone(),
            version: row.version.clone(),
            repository: row.repository.clone(),
            bytes,
        });
    }
    if let Some(game_data) = parts.iter_mut().find(|size| size.part == Part::GameData) {
        game_data.builds = builds;
    }
    Ok(Measured {
        folder: folder.to_owned(),
        parts,
        total,
    })
}

enum Scope {
    Root,
    Game,
    Tools,
    Setup,
    PreparedLarp,
    /// A prepared larp folder no start uses, and what in it is SixStar's.
    UnusedLarp(Rc<Own>),
    Package(&'static str),
    Maker(BuildFolder),
    /// The work on a version.
    Work,
    Subtree(Part),
}

struct Scan<'a> {
    /// The data folder.
    folder: &'a Path,
    layout: &'a Layout,
    cancel: &'a Cancel,
    report: &'a mut dyn FnMut(Progress),
    sizes: [u64; 6],
    seen: HashSet<Identity>,
    /// The least time between two reports.
    every: Duration,
    reported_at: Instant,
    /// The parts counted further since they were last told, and the slot told last.
    untold: [bool; 6],
    told: usize,
}

impl Scan<'_> {
    fn run(&mut self) -> Result<[u64; 6], Error> {
        let mut stack: Vec<(PathBuf, Scope)> = vec![(self.folder.to_owned(), Scope::Root)];
        while let Some((dir, scope)) = stack.pop() {
            self.check_cancel()?;
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if vanished(&error) => continue,
                Err(source) => {
                    return Err(Error::File { path: dir, source });
                }
            };
            let mut names: Vec<OsString> = Vec::new();
            for entry in entries {
                self.check_cancel()?;
                match entry {
                    Ok(entry) => names.push(entry.file_name()),
                    Err(error) if vanished(&error) => {}
                    Err(source) => {
                        return Err(Error::File { path: dir, source });
                    }
                }
            }
            names.sort();
            let mut subfolders = Vec::new();
            for name in names {
                self.check_cancel()?;
                let path = dir.join(&name);
                let meta = match fs::symlink_metadata(&path) {
                    Ok(meta) => meta,
                    Err(error) if vanished(&error) => continue,
                    Err(source) => return Err(Error::File { path, source }),
                };
                let (part, next) = self.classify(&scope, &name, &path, &meta);
                if !is_link(&meta) && meta.is_dir() {
                    if let Some(next) = next {
                        subfolders.push((path, next));
                    }
                } else {
                    self.count(&path, &meta, part)?;
                }
            }
            stack.extend(subfolders.into_iter().rev());
        }
        self.check_cancel()?;
        // The last figure of each part, whatever the time since the one before.
        while self.untold.contains(&true) {
            self.emit()?;
        }
        Ok(self.sizes)
    }

    fn classify(
        &self,
        scope: &Scope,
        name: &OsStr,
        path: &Path,
        meta: &Metadata,
    ) -> (Part, Option<Scope>) {
        let text = name.to_str();
        let dir_real = !is_link(meta) && meta.is_dir();
        match scope {
            Scope::Root => match text {
                Some(GAME) => (Part::GameData, Some(Scope::Game)),
                Some(TOOLS) => (Part::GameData, Some(Scope::Tools)),
                Some(LOGS) => (Part::Logs, Some(Scope::Subtree(Part::Logs))),
                _ => (Part::GameData, Some(Scope::Subtree(Part::GameData))),
            },
            Scope::Game => match text {
                Some(PREFIX) => {
                    let part = counted_as(Part::WindowsFolder);
                    (part, Some(Scope::Subtree(part)))
                }
                Some(CACHE) => (Part::ShaderCache, Some(Scope::Subtree(Part::ShaderCache))),
                Some(UMU) => {
                    let part = counted_as(Part::Proton);
                    (part, Some(Scope::Subtree(part)))
                }
                _ => (Part::GameData, Some(Scope::Subtree(Part::GameData))),
            },
            Scope::Tools => {
                if text == Some(".setup") {
                    return (Part::GameData, Some(Scope::Setup));
                }
                if let Some(text) = text {
                    if let Some(build) = self.layout.build(text) {
                        return (Part::GameData, Some(Scope::Maker(build.clone())));
                    }
                    if let Some(package) = usage::package(text) {
                        return (usage::package_part(package), Some(Scope::Package(package)));
                    }
                    if let Some(part) = old_package(text) {
                        return (part, Some(Scope::Subtree(part)));
                    }
                }
                (Part::GameData, Some(Scope::Subtree(Part::GameData)))
            }
            Scope::Setup => {
                if text == Some("larp") {
                    return (Part::GameData, Some(Scope::PreparedLarp));
                }
                (Part::GameData, Some(Scope::Subtree(Part::GameData)))
            }
            Scope::PreparedLarp => {
                if self.layout.known
                    && dir_real
                    && !self.layout.uses_prepared(name)
                    && !path
                        .parent()
                        .is_some_and(|folders| is_switching(folders, name))
                {
                    let own = Rc::new(Own::of(self.folder, name));
                    return (Part::GameData, Some(Scope::UnusedLarp(own)));
                }
                (Part::GameData, Some(Scope::Subtree(Part::GameData)))
            }
            Scope::UnusedLarp(own) => {
                let part = if !dir_real && own.made(path, meta) {
                    Part::DownloadedUpdates
                } else {
                    Part::GameData
                };
                (part, Some(Scope::UnusedLarp(Rc::clone(own))))
            }
            Scope::Work => {
                let ours = text.is_some_and(|name| {
                    if dir_real {
                        [fetch::NEW, fetch::OLD].contains(&name)
                    } else {
                        fetch::WORK_FILES.contains(&name)
                    }
                });
                let part = if ours {
                    Part::DownloadedUpdates
                } else {
                    Part::GameData
                };
                (part, Some(Scope::Subtree(part)))
            }
            Scope::Package(package) => {
                let package = *package;
                if !self.layout.known {
                    let part = usage::package_part(package);
                    return (part, Some(Scope::Subtree(part)));
                }
                if text.is_some_and(|version| self.layout.is_used(package, version)) {
                    let part = usage::package_part(package);
                    return (part, Some(Scope::Subtree(part)));
                }
                if dir_real && fetch::is_work(name) {
                    return (Part::GameData, Some(Scope::Work));
                }
                if dir_real {
                    match version_kind(path) {
                        VersionKind::Recorded => {
                            return (
                                Part::DownloadedUpdates,
                                Some(Scope::Subtree(Part::DownloadedUpdates)),
                            );
                        }
                        VersionKind::Unknown => {
                            let part = usage::package_part(package);
                            return (part, Some(Scope::Subtree(part)));
                        }
                        VersionKind::Unrecorded | VersionKind::NotAVersion => {}
                    }
                }
                (Part::GameData, Some(Scope::Subtree(Part::GameData)))
            }
            Scope::Maker(build) => {
                if !self.layout.known {
                    return (Part::GameData, Some(Scope::Subtree(Part::GameData)));
                }
                if text.is_some_and(|name| build.slots.iter().any(|slot| slot == name)) {
                    return (Part::GameData, Some(Scope::Subtree(Part::GameData)));
                }
                if build.installed && build.slots.is_empty() {
                    return (Part::GameData, Some(Scope::Subtree(Part::GameData)));
                }
                if dir_real && fetch::is_work(name) {
                    return (Part::GameData, Some(Scope::Work));
                }
                if dir_real && version_kind(path) == VersionKind::Recorded {
                    return (
                        Part::DownloadedUpdates,
                        Some(Scope::Subtree(Part::DownloadedUpdates)),
                    );
                }
                (Part::GameData, Some(Scope::Subtree(Part::GameData)))
            }
            Scope::Subtree(part) => (*part, Some(Scope::Subtree(*part))),
        }
    }

    fn count(&mut self, path: &Path, meta: &Metadata, part: Part) -> Result<(), Error> {
        let Some(bytes) = counted_bytes(&mut self.seen, path, meta) else {
            return Ok(());
        };
        let index = slot(part);
        self.sizes[index] = self.sizes[index].saturating_add(bytes);
        self.untold[index] = true;
        if self.reported_at.elapsed() >= self.every {
            self.emit()?;
        }
        Ok(())
    }

    /// Tells how far one part is. The parts take turns, so that one whose entries ended soon after
    /// a report does not keep an old figure until the end.
    fn emit(&mut self) -> Result<(), Error> {
        self.check_cancel()?;
        let turns = Part::ALL.iter().cycle().skip(self.told + 1);
        let Some(&part) = turns
            .take(Part::ALL.len())
            .find(|&&part| self.untold[slot(part)])
        else {
            return Ok(());
        };
        let total = Part::ALL
            .iter()
            .map(|&p| self.sizes[slot(p)])
            .fold(0, u64::saturating_add);
        self.told = slot(part);
        self.untold[self.told] = false;
        (self.report)(Progress {
            part,
            bytes: self.sizes[self.told],
            total,
        });
        self.reported_at = Instant::now();
        self.check_cancel()
    }

    fn check_cancel(&self) -> Result<(), Error> {
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }
}

/// The part a folder of `part` is counted under: on a system without it, the downloads row.
fn counted_as(part: Part) -> Part {
    if Part::ALL.contains(&part) {
        part
    } else {
        Part::DownloadedUpdates
    }
}

/// An old Proton or runtime folder under `tools/` on a system without Proton counts as downloads.
fn old_package(name: &str) -> Option<Part> {
    #[cfg(windows)]
    if matches!(name, "proton" | "runtime") {
        return Some(Part::DownloadedUpdates);
    }
    let _ = name;
    None
}

fn slot(part: Part) -> usize {
    match part {
        Part::GameData => 0,
        Part::Proton => 1,
        Part::WindowsFolder => 2,
        Part::ShaderCache => 3,
        Part::DownloadedUpdates => 4,
        Part::Logs => 5,
    }
}

/// What happens between two reports, with no least time between them: each entry is told.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::state::Settings;

    /// A data folder with three files of 2 bytes in the game's own folder and in its shader cache,
    /// and what the measurement of it told and gave back.
    fn measured(
        mut told: impl FnMut(&Path, &Cancel, &Progress),
    ) -> (Vec<Progress>, Result<Measured, Error>) {
        let data = tempfile::tempdir().expect("a data folder");
        for folder in ["game/data", "game/cache"] {
            let folder = data.path().join(folder);
            fs::create_dir_all(&folder).expect("make the folder");
            for name in ["a", "b", "c"] {
                fs::write(folder.join(name), "xx").expect("write the file");
            }
        }
        let settings = Settings::default();
        let context = Context {
            updates: None,
            card: None,
            settings: &settings,
        };
        let cancel = Cancel::default();
        let mut reports = Vec::new();
        let result = measure_every(
            Duration::ZERO,
            data.path(),
            &context,
            &cancel,
            &mut |progress| {
                told(data.path(), &cancel, &progress);
                reports.push(progress);
            },
        );
        (reports, result)
    }

    #[test]
    fn the_figures_grow_as_the_entries_are_counted() {
        let (reports, result) = measured(|_, _, _| {});
        assert_eq!(result.expect("the measurement").total, 12);
        let of = |part: Part| -> Vec<u64> {
            reports
                .iter()
                .filter(|progress| progress.part == part)
                .map(|progress| progress.bytes)
                .collect()
        };
        assert_eq!(of(Part::GameData), [2, 4, 6], "{reports:?}");
        assert_eq!(of(Part::ShaderCache), [2, 4, 6], "{reports:?}");
        let totals: Vec<u64> = reports.iter().map(|progress| progress.total).collect();
        assert_eq!(totals, [2, 4, 6, 8, 10, 12]);
    }

    #[test]
    fn a_cancel_between_two_entries_ends_the_measurement() {
        let (reports, result) = measured(|_, cancel, _| cancel.cancel());
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        assert_eq!(reports.len(), 1, "{reports:?}");
    }

    /// The last name of a folder is gone before its turn, after the folder was listed.
    #[test]
    fn a_file_that_vanishes_while_measured_is_no_error() {
        let (_, result) = measured(|data, _, progress| {
            if progress.part == Part::GameData && progress.bytes == 2 {
                fs::remove_file(data.join("game/data/c")).expect("remove the pending file");
            }
        });
        assert_eq!(result.expect("a vanished file is no error").total, 10);
    }

    #[test]
    fn the_game_mods_folder_and_its_set_aside_count_as_game_data() {
        let data = tempfile::tempdir().expect("a data folder");
        for (path, bytes) in [
            ("game/mods/m/data.txt", "four"),
            ("game/mods-set-aside/evil.asi", "seven!!"),
        ] {
            let file = data.path().join(path);
            fs::create_dir_all(file.parent().expect("a parent")).expect("make the folder");
            fs::write(file, bytes).expect("write the file");
        }
        let settings = Settings::default();
        let context = Context {
            updates: None,
            card: None,
            settings: &settings,
        };
        let cancel = Cancel::default();
        let mut reports = Vec::new();
        let measured = measure_every(
            Duration::ZERO,
            data.path(),
            &context,
            &cancel,
            &mut |progress| reports.push(progress),
        )
        .expect("the measurement");
        assert_eq!(measured.total, 11);
        assert_eq!(
            reports
                .iter()
                .filter(|progress| progress.part == Part::GameData)
                .map(|progress| progress.bytes)
                .next_back(),
            Some(11)
        );
    }
}
