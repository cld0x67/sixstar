//! `game\mods-windows` in the data folder, where the game loads mods and may write. Each start
//! brings it in line with the enabled mods, keeping what the game or the person changed.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::super::fetch::{self, Hasher, Sha256};
use super::{Error, Installed, Owner, Store, Tools, files, folded, transaction};

const GAME: &str = "game";
const MODS: &str = "mods-windows";
const SET_ASIDE: &str = "mods-windows-set-aside";
/// The changed files of a mod whose place another mod's file has now.
const KEPT: &str = "mods-windows-kept";
const RECORD: &str = "game-mods.json";
const RECORD_WRITING: &str = ".game-mods-writing";
const WRITING: &str = ".sixstar-mods-writing";
const FORMAT: u32 = 1;
const LIMIT: u64 = 8 << 20;
const ENTRIES: usize = 65_536;

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Record {
    format: u32,
    /// The checksums of what SixStar last put at each path.
    files: BTreeMap<String, Vec<Sha256>>,
    /// Whose copy each file is.
    whose: BTreeMap<String, Owner>,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            format: FORMAT,
            files: BTreeMap::new(),
            whose: BTreeMap::new(),
        }
    }
}

impl Record {
    /// The record, whether one was there, and whether none could be read: when it is gone or
    /// damaged, the packages say which files are SixStar's.
    fn read(path: &Path) -> Result<(Self, bool, bool), Error> {
        match fs::symlink_metadata(path) {
            Err(error) if files::is_gone(&error) => return Ok((Self::default(), false, true)),
            Err(error) => return Err(game_error(path, error)),
            Ok(found) if found.file_type().is_symlink() => {
                return Err(Error::Linked(path.to_owned()));
            }
            Ok(_) => {}
        }
        // A held record is whole; reading it as damaged would lose whose each file is.
        let file = match files::patient(path, || File::open(path)).map_err(Error::from) {
            Err(error @ Error::InUse(_)) => return Err(error),
            opened => opened.ok(),
        };
        match file.and_then(Self::parse) {
            Some(record) => Ok((record, true, false)),
            None => Ok((Self::default(), true, true)),
        }
    }

    fn parse(file: File) -> Option<Self> {
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > LIMIT {
            return None;
        }
        let record: Self = serde_json::from_slice(&bytes).ok()?;
        let keys_ok = record.files.keys().all(|key| super::path(key).is_ok())
            && record.whose.keys().all(|key| super::path(key).is_ok());
        let mut seen = HashSet::new();
        let unique = record.files.keys().all(|key| seen.insert(folded(key)));
        (record.format == FORMAT && keys_ok && unique).then_some(record)
    }

    fn key_of(&self, key: &str) -> Option<String> {
        let want = folded(key);
        self.files
            .keys()
            .find(|known| folded(known) == want)
            .cloned()
    }

    fn list(&self, key: &str) -> Option<&Vec<Sha256>> {
        let want = folded(key);
        self.files
            .iter()
            .find(|(known, _)| folded(known) == want)
            .map(|(_, list)| list)
    }

    fn whose_at(&self, key: &str) -> Option<Owner> {
        let want = folded(key);
        self.whose
            .iter()
            .find(|(known, _)| folded(known) == want)
            .map(|(_, whose)| *whose)
    }

    fn set(&mut self, key: &str, list: Vec<Sha256>) -> bool {
        if let Some(old) = self.key_of(key) {
            let before = self.files.remove(&old).unwrap_or_default();
            if let Some(whose) = self.whose.remove(&old) {
                self.whose.insert(key.to_owned(), whose);
            }
            let changed = old != key || before != list;
            self.files.insert(key.to_owned(), list);
            return changed;
        }
        self.files.insert(key.to_owned(), list);
        true
    }

    fn set_whose(&mut self, key: &str, whose: Owner) -> bool {
        let want = folded(key);
        let others: Vec<String> = self
            .whose
            .keys()
            .filter(|known| known.as_str() != key && folded(known) == want)
            .cloned()
            .collect();
        for other in others {
            self.whose.remove(&other);
        }
        if self.whose.get(key) == Some(&whose) {
            return false;
        }
        self.whose.insert(key.to_owned(), whose);
        true
    }

    fn drop_key(&mut self, key: &str) -> bool {
        let mut removed = if let Some(old) = self.key_of(key) {
            self.files.remove(&old);
            true
        } else {
            false
        };
        let want = folded(key);
        let olds: Vec<String> = self
            .whose
            .keys()
            .filter(|known| folded(known) == want)
            .cloned()
            .collect();
        for old in olds {
            self.whose.remove(&old);
            removed = true;
        }
        removed
    }
}

#[derive(Clone)]
struct Desired {
    /// The path as the mod, helper or release spells it now.
    key: String,
    source: PathBuf,
    whose: Owner,
    code: bool,
}

/// Brings `game\mods-windows` in line with the enabled mods, and with the `mods` folders of the
/// release at `root`, whose program is `executable`, when a mod of the Mods page is on.
pub(crate) fn sync(
    tools: &Tools,
    root: &Path,
    executable: &Path,
    any_on: bool,
) -> Result<(), Error> {
    tools.check()?;
    let store_dir = tools.store();
    match files::directory(&store_dir) {
        Ok(_) => if let Err(_leftover) = fs::remove_file(store_dir.join(RECORD_WRITING)) {},
        Err(error) if files::is_gone(&error) => {}
        Err(error) => return Err(game_error(&store_dir, error)),
    }
    let record_path = store_dir.join(RECORD);
    let (record, has_record, fallback) = Record::read(&record_path)?;
    let packages = if any_on || fallback {
        Some(transaction::read(tools)?)
    } else {
        None
    };
    let desired = match &packages {
        Some(packages) if any_on => desired(tools, root, executable, packages)?,
        _ => BTreeMap::new(),
    };
    let game_path = tools.data().join(GAME);
    match fs::DirBuilder::new().create(&game_path) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(game_error(&game_path, error)),
    }
    drop(files::directory(&game_path).map_err(|error| game_error(&game_path, error))?);
    let mut sync = Sync {
        tools,
        game_path: game_path.clone(),
        mods_path: game_path.join(MODS),
        writing: game_path.join(WRITING),
        record_path,
        record,
        has_record,
        dirty: false,
        seen: HashSet::new(),
        desired,
        packages,
        fallback,
    };
    sync.run()?;
    tools.check()?;
    Ok(())
}

/// Refuses what [`sync`] would refuse of the files the game is to load, and writes nothing.
pub(crate) fn check(tools: &Tools, root: &Path, executable: &Path) -> Result<(), Error> {
    desired(tools, root, executable, &transaction::read(tools)?).map(drop)
}

/// Moves `path` to the set-aside folder of `game`, beside what is there already.
pub(crate) fn set_aside(game: &Path, path: &Path) -> Result<(), Error> {
    folder(game)?;
    let aside = game.join(SET_ASIDE);
    folder(&aside)?;
    let name = path.file_name().ok_or(Error::Path)?;
    let mut taken = HashSet::new();
    for entry in fs::read_dir(&aside).map_err(|error| game_error(&aside, error))? {
        let entry = entry.map_err(|error| game_error(&aside, error))?;
        if let Some(name) = entry.file_name().to_str() {
            taken.insert(folded(name));
        }
    }
    let base = name.to_string_lossy();
    let mut dest = name.to_os_string();
    let mut number = 2_u32;
    while taken.contains(&folded(&dest.to_string_lossy())) {
        dest = OsString::from(format!("{base} ({number})"));
        number += 1;
    }
    let target = aside.join(&dest);
    files::patient(path, || fs::rename(path, &target)).map_err(|error| game_error(&aside, error))
}

fn desired(
    tools: &Tools,
    root: &Path,
    executable: &Path,
    store: &Store,
) -> Result<BTreeMap<String, Desired>, Error> {
    let packages = tools.store();
    let mut out = BTreeMap::new();
    for (name, slot) in transaction::loaded(store) {
        let source = at(&packages.join(slot), name);
        insert(&mut out, name, source, whose(store, slot))?;
    }
    for (name, source) in own_files(root, executable)? {
        insert(&mut out, &name, source, Owner::new("build", ""))?;
    }
    Ok(out)
}

/// The mod, helper or build a loaded file comes from, the same after an update.
fn whose(store: &Store, slot: &str) -> Owner {
    let item = store.installed.iter().find(|item| item.slot == slot);
    item.map_or_else(|| Owner::new("helper", ""), Installed::owner)
}

fn insert(
    out: &mut BTreeMap<String, Desired>,
    name: &str,
    source: PathBuf,
    whose: Owner,
) -> Result<(), Error> {
    let key = folded(name);
    if out.contains_key(&key) {
        return Err(Error::BuildConflict(name.to_owned()));
    }
    super::path(name)?;
    let code = code_name(OsStr::new(name));
    out.insert(
        key,
        Desired {
            key: name.to_owned(),
            source,
            whose,
            code,
        },
    );
    Ok(())
}

/// The files the played build brings under its own `mods` folders, by their path in the folder.
fn own_files(root: &Path, executable: &Path) -> Result<BTreeMap<String, PathBuf>, Error> {
    let mut out = BTreeMap::new();
    let mut taken = HashSet::new();
    let parent = executable.parent().unwrap_or_else(|| Path::new(""));
    let mut folders = vec![root.to_owned()];
    let bin = root.join(parent);
    if bin != root {
        folders.push(bin);
    }
    for folder in folders {
        let mods = folder.join("mods");
        let meta = match fs::symlink_metadata(&mods) {
            Err(error) if files::is_gone(&error) => continue,
            other => other.map_err(Error::from)?,
        };
        if !meta.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&mods).map_err(Error::from)? {
            let entry = entry.map_err(Error::from)?;
            let name = entry.file_name();
            let key = name.to_str().ok_or(Error::Path)?.to_owned();
            if !taken.insert(folded(&key)) && folder != root {
                continue;
            }
            walk_own(&entry.path(), &key, &mut out)?;
        }
    }
    Ok(out)
}

fn walk_own(path: &Path, relative: &str, out: &mut BTreeMap<String, PathBuf>) -> Result<(), Error> {
    let meta = fs::symlink_metadata(path).map_err(Error::from)?;
    if meta.file_type().is_symlink() {
        return Err(Error::Linked(path.to_owned()));
    }
    if meta.is_dir() {
        let mut count = 0_usize;
        for entry in fs::read_dir(path).map_err(Error::from)? {
            count += 1;
            if count > ENTRIES {
                return Err(Error::Limit);
            }
            let entry = entry.map_err(Error::from)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or(Error::Path)?;
            walk_own(&entry.path(), &format!("{relative}/{name}"), out)?;
        }
    } else if meta.is_file() {
        super::path(relative)?;
        out.insert(relative.to_owned(), path.to_owned());
    } else {
        return Err(Error::Path);
    }
    Ok(())
}

fn code_name(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dll") || ext.eq_ignore_ascii_case("asi"))
}

fn is_code(key: &str) -> bool {
    code_name(OsStr::new(key))
}

#[derive(Clone, Copy)]
enum Step {
    Prepared,
    Marked,
    Written,
    Done,
}

#[cfg(test)]
fn step(step: Step, path: &Path) -> Result<(), Error> {
    let name = match step {
        Step::Prepared => "game_prepared",
        Step::Marked => "game_marked",
        Step::Written => "game_written",
        Step::Done => "game_done",
    };
    fault::point(name).map_err(|source| game_error(path, source))
}

#[cfg(not(test))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the same call sites in tests and in the program"
)]
fn step(_step: Step, _path: &Path) -> Result<(), Error> {
    Ok(())
}

fn game_error(path: &Path, source: io::Error) -> Error {
    match Error::from(source) {
        Error::File(source) => {
            if matches!(
                source.kind(),
                ErrorKind::StorageFull | ErrorKind::QuotaExceeded
            ) {
                Error::Space(path.to_owned())
            } else {
                Error::GameFile {
                    path: path.to_owned(),
                    source,
                }
            }
        }
        other => other,
    }
}

/// The path of a recorded name below `root`.
fn at(root: &Path, name: &str) -> PathBuf {
    let mut path = root.to_owned();
    for part in name.split('/') {
        path.push(part);
    }
    path
}

/// Makes `path` a folder, refusing a link or anything else at its place.
fn folder(path: &Path) -> Result<(), Error> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_symlink() => Err(Error::Linked(path.to_owned())),
        Ok(found) if found.is_dir() => Ok(()),
        Ok(_) => Err(game_error(path, ErrorKind::NotADirectory.into())),
        Err(error) if files::is_gone(&error) => match fs::DirBuilder::new().create(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                match fs::symlink_metadata(path) {
                    Ok(found) if found.file_type().is_symlink() => {
                        Err(Error::Linked(path.to_owned()))
                    }
                    Ok(found) if found.is_dir() => Ok(()),
                    _ => Err(game_error(path, ErrorKind::NotADirectory.into())),
                }
            }
            Err(error) => Err(game_error(path, error)),
        },
        Err(error) => Err(game_error(path, error)),
    }
}

/// The folders of `key` below `root`, made when missing.
fn parent(root: &Path, key: &str) -> Result<PathBuf, Error> {
    super::path(key)?;
    let mut path = root.to_owned();
    let parts: Vec<&str> = key.split('/').collect();
    for part in &parts[..parts.len().saturating_sub(1)] {
        path.push(part);
        folder(&path)?;
    }
    Ok(path)
}

/// Makes the folders where the files of `whose` wait, below `kept`, refusing a link at any of
/// them, and gives the last.
fn kept_folder(kept: &Path, whose: Owner) -> Result<PathBuf, Error> {
    folder(kept)?;
    let mut path = kept.to_owned();
    for part in whose.folder().components() {
        path.push(part);
        folder(&path)?;
    }
    Ok(path)
}

fn open_own(path: &Path) -> io::Result<File> {
    files::look(path)?;
    let file = files::patient(path, || File::open(path))?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::new(ErrorKind::InvalidData, "not a regular file"))
    }
}

fn hash_file(file: &mut File) -> io::Result<Sha256> {
    let mut hash = Hasher::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let count = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hash.update(&buffer[..count]);
    }
    Ok(hash.finish())
}

struct Sync<'a> {
    tools: &'a Tools,
    game_path: PathBuf,
    mods_path: PathBuf,
    writing: PathBuf,
    record_path: PathBuf,
    record: Record,
    has_record: bool,
    dirty: bool,
    /// The folded keys of the entries the folder still holds.
    seen: HashSet<String>,
    /// The files the folder should hold now, keyed by their folded names.
    desired: BTreeMap<String, Desired>,
    /// The packages, when the record alone cannot say whose a file is.
    packages: Option<Store>,
    fallback: bool,
}

impl Sync<'_> {
    fn at_key(&self, key: &str) -> PathBuf {
        at(&self.mods_path, key)
    }

    fn run(&mut self) -> Result<(), Error> {
        self.unlink_writing()?;
        let local: HashSet<Owner> = self
            .desired
            .values()
            .filter(|want| !want.code && want.whose.code.is_some())
            .map(|want| want.whose)
            .collect();
        let mut exists = false;
        match fs::symlink_metadata(&self.mods_path) {
            Err(error) if files::is_gone(&error) => {}
            Err(error) => return Err(game_error(&self.mods_path, error)),
            Ok(found) if found.file_type().is_symlink() => {
                let shown = self.mods_path.clone();
                self.move_aside(&shown, &shown)?;
            }
            Ok(found) if found.is_dir() => exists = true,
            Ok(_) => return Err(Error::Stray(self.mods_path.clone())),
        }
        if !exists && !self.desired.is_empty() {
            fs::DirBuilder::new()
                .create(&self.mods_path)
                .map_err(|error| game_error(&self.mods_path, error))?;
            exists = true;
        }
        if exists {
            let keys: Vec<String> = self.desired.values().map(|want| want.key.clone()).collect();
            for key in &keys {
                self.respell(key)?;
            }
            let root = self.mods_path.clone();
            self.visit(&root, Some(""))?;
        }
        let missing = std::mem::take(&mut self.desired);
        for (_, want) in missing {
            self.seen.insert(folded(&want.key));
            self.install(&want)?;
        }
        let stale: Vec<String> = self
            .record
            .files
            .keys()
            .filter(|key| !self.seen.contains(&folded(key)))
            .cloned()
            .collect();
        for key in stale {
            self.record.drop_key(&key);
            self.dirty = true;
        }
        self.save()?;
        // A mod with a folder there is not new any more: it starts with its own settings from now
        // on, or with its defaults, and with no other's.
        for whose in local {
            kept_folder(&self.game_path.join(KEPT), whose)?;
        }
        Ok(())
    }

    fn unlink_writing(&self) -> Result<(), Error> {
        let writing = self.writing.clone();
        match files::patient(&writing, || fs::remove_file(&writing)) {
            Ok(()) => Ok(()),
            Err(error) if files::is_gone(&error) => Ok(()),
            Err(error) => Err(game_error(&writing, error)),
        }
    }

    /// Gives an entry the letters a mod names it in now, and moves the record's names along.
    fn respell(&mut self, key: &str) -> Result<(), Error> {
        let mut dir = self.mods_path.clone();
        let mut at_byte = 0_usize;
        let mut index = 0_usize;
        for part in key.split('/') {
            let end = at_byte + part.len();
            let shown = self.at_key(&key[..end]);
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => {
                    let mut names = Vec::new();
                    for entry in entries {
                        names.push(
                            entry
                                .map_err(|error| game_error(&shown, error))?
                                .file_name(),
                        );
                    }
                    names
                }
                Err(error) if files::is_gone(&error) => break,
                Err(error) => return Err(game_error(&shown, error)),
            };
            let exact = entries.iter().any(|name| name.to_str() == Some(part));
            if !exact {
                let above = &key[..at_byte];
                let mut chosen: Option<String> = None;
                for name in &entries {
                    let Some(text) = name.to_str() else {
                        continue;
                    };
                    if folded(text) != folded(part) {
                        continue;
                    }
                    let candidate = format!("{above}{text}");
                    let want = folded(&candidate);
                    let known = self.record.files.keys().any(|recorded| {
                        let known = folded(recorded);
                        known == want
                            || known
                                .strip_prefix(&want)
                                .is_some_and(|rest| rest.starts_with('/'))
                    });
                    if known {
                        chosen = Some(text.to_owned());
                        break;
                    }
                    if chosen.is_none() {
                        chosen = Some(text.to_owned());
                    }
                }
                let Some(other) = chosen else {
                    break;
                };
                let old_path = dir.join(&other);
                match fs::symlink_metadata(&old_path) {
                    Ok(found) if found.file_type().is_symlink() => break,
                    Err(error) if files::is_gone(&error) => break,
                    Err(error) => return Err(game_error(&shown, error)),
                    Ok(_) => {}
                }
                let old_parts: Vec<String> = key
                    .split('/')
                    .take(index)
                    .chain(std::iter::once(other.as_str()))
                    .map(str::to_owned)
                    .collect();
                let new_parts: Vec<String> =
                    key.split('/').take(index + 1).map(str::to_owned).collect();
                let moved: Vec<(String, String)> = self
                    .record
                    .files
                    .keys()
                    .filter_map(|name| {
                        let parts: Vec<&str> = name.split('/').collect();
                        if parts.len() < new_parts.len()
                            || !parts
                                .iter()
                                .zip(old_parts.iter())
                                .all(|(a, b)| folded(a) == folded(b))
                        {
                            return None;
                        }
                        let mut after: Vec<String> = new_parts.clone();
                        after.extend(
                            parts[new_parts.len()..]
                                .iter()
                                .map(|part| (*part).to_owned()),
                        );
                        Some((name.clone(), after.join("/")))
                    })
                    .collect();
                for (before, after) in moved {
                    if before == after {
                        continue;
                    }
                    let list = self.record.files.remove(&before).unwrap_or_default();
                    self.record.files.insert(after.clone(), list);
                    if let Some(whose) = self.record.whose.remove(&before) {
                        self.record.whose.insert(after, whose);
                    }
                    self.dirty = true;
                }
                self.save()?;
                step(Step::Marked, &shown)?;
                let new_path = dir.join(part);
                files::patient(&old_path, || fs::rename(&old_path, &new_path))
                    .map_err(|error| game_error(&shown, error))?;
                step(Step::Written, &shown)?;
            }
            let next = dir.join(part);
            match fs::symlink_metadata(&next) {
                Ok(found) if found.is_dir() && !found.file_type().is_symlink() => dir = next,
                _ => break,
            }
            at_byte = end + 1;
            index += 1;
        }
        Ok(())
    }

    fn visit(&mut self, dir: &Path, rel: Option<&str>) -> Result<(), Error> {
        let shown = match rel {
            Some(rel) if !rel.is_empty() => self.at_key(rel),
            _ => self.mods_path.clone(),
        };
        let mut names: Vec<OsString> = Vec::new();
        for entry in fs::read_dir(dir).map_err(|error| game_error(&shown, error))? {
            let entry = entry.map_err(|error| game_error(&shown, error))?;
            if names.len() == ENTRIES {
                return Err(Error::Limit);
            }
            names.push(entry.file_name());
        }
        names.sort_unstable();
        for name in names {
            let key = rel.and_then(|rel| {
                name.to_str().map(|name| {
                    if rel.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{rel}/{name}")
                    }
                })
            });
            let actual = dir.join(&name);
            let shown = key
                .as_deref()
                .map_or_else(|| self.mods_path.join(&name), |key| self.at_key(key));
            let found = match fs::symlink_metadata(&actual) {
                Err(error) if files::is_gone(&error) => continue,
                Err(error) => return Err(game_error(&shown, error)),
                Ok(found) => found,
            };
            if found.file_type().is_symlink() {
                self.link(&actual, &name, key)?;
            } else if found.is_dir() {
                if let Some(key) = &key
                    && self.record.drop_key(key)
                {
                    self.dirty = true;
                }
                let next = key.clone();
                self.visit(&actual, next.as_deref())?;
                if let Some(key) = &key {
                    let folded_key = folded(key);
                    let wanted = self.desired.contains_key(&folded_key);
                    let below = key
                        .match_indices('/')
                        .any(|(at, _)| self.desired.contains_key(&folded(&key[..at])));
                    if (wanted || below)
                        && files::patient(&actual, || fs::remove_dir(&actual)).is_err()
                        && wanted
                    {
                        return Err(Error::Stray(shown));
                    }
                }
            } else if found.is_file() {
                self.regular(&actual, &name, key)?;
            } else {
                if let Some(key) = &key {
                    self.seen.insert(folded(key));
                }
                if code_name(&name) {
                    self.move_aside(&actual, &shown)?;
                    if let Some(key) = &key {
                        self.drop_key(key);
                        self.save()?;
                    }
                }
            }
        }
        Ok(())
    }

    /// A junction or symlink is one entry, never entered: moved aside when it is code's or
    /// stands where SixStar wants to write, left alone otherwise.
    fn link(&mut self, path: &Path, name: &OsStr, key: Option<String>) -> Result<(), Error> {
        let Some(key) = key else {
            if code_name(name) {
                let shown = self.mods_path.join(name);
                self.move_aside(path, &shown)?;
            }
            return Ok(());
        };
        let shown = self.at_key(&key);
        let folded_key = folded(&key);
        let wanted = self.desired.keys().any(|want| {
            *want == folded_key
                || want
                    .strip_prefix(&folded_key)
                    .is_some_and(|rest| rest.starts_with('/'))
                || folded_key
                    .strip_prefix(want.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        });
        if is_code(&key) || wanted {
            self.move_aside(path, &shown)?;
            self.drop_key(&key);
            self.save()?;
        }
        Ok(())
    }

    fn regular(&mut self, path: &Path, name: &OsStr, key: Option<String>) -> Result<(), Error> {
        let Some(key) = key else {
            let shown = self.mods_path.join(name);
            if code_name(name) {
                self.move_aside(path, &shown)?;
            }
            return Ok(());
        };
        self.seen.insert(folded(&key));
        let shown = self.at_key(&key);
        let folded_key = folded(&key);
        let Some(want) = self.desired.remove(&folded_key) else {
            let actual = self.hash_existing(path, &shown)?;
            let owned = self.owned(&key, &actual);
            if owned {
                files::patient(path, || fs::remove_file(path))
                    .map_err(|error| game_error(&shown, error))?;
                step(Step::Written, &shown)?;
                self.drop_key(&key);
                self.save()?;
                return step(Step::Done, &shown);
            }
            if is_code(&key) {
                self.move_aside(path, &shown)?;
                self.drop_key(&key);
                self.save()?;
            }
            return Ok(());
        };
        let actual = self.hash_existing(path, &shown)?;
        // A person marks a file read-only to keep it, and Windows replaces none that is.
        let is_kept = !want.code
            && fs::symlink_metadata(path).is_ok_and(|found| found.permissions().readonly());
        let owned = !is_kept && self.owned(&key, &actual);
        if want.code {
            if owned {
                self.accept(&want, &actual)?;
                return Ok(());
            }
            self.move_aside(path, &shown)?;
            self.drop_key(&key);
            self.save()?;
            return self.install(&want);
        }
        let before = self.record.whose_at(&key);
        if let Some(before) = before.filter(|before| *before != want.whose) {
            if !owned {
                self.keep(path, &key, before)?;
            }
            return self.install(&want);
        }
        if owned {
            self.accept(&want, &actual)?;
        }
        Ok(())
    }

    /// Brings a file SixStar last put there to the present version.
    fn accept(&mut self, want: &Desired, actual: &Sha256) -> Result<(), Error> {
        if self.record.set_whose(&want.key, want.whose) {
            self.dirty = true;
        }
        let wanted = self.hash_source(&want.source)?;
        if wanted == *actual {
            if self.record.set(&want.key, vec![*actual]) {
                self.dirty = true;
            }
            return self.save();
        }
        let old = self.record.list(&want.key).cloned();
        self.put_copy(&want.key, &want.source, old.as_ref(), want.whose)
    }

    fn install(&mut self, want: &Desired) -> Result<(), Error> {
        let key = &want.key;
        if self.record.set_whose(key, want.whose) {
            self.dirty = true;
        }
        if !want.code && self.bring_back(key, want.whose)? {
            return Ok(());
        }
        let old = self.record.list(key).cloned();
        self.put_copy(key, &want.source, old.as_ref(), want.whose)
    }

    fn owned(&self, key: &str, actual: &Sha256) -> bool {
        if self
            .record
            .list(key)
            .is_some_and(|list| list.contains(actual))
        {
            return true;
        }
        if !self.fallback {
            return false;
        }
        let Some(store) = &self.packages else {
            return false;
        };
        let want = folded(key);
        let root = self.tools.store();
        let records = store
            .installed
            .iter()
            .map(|item| (&item.slot, &item.contents))
            .chain(
                store
                    .helpers
                    .iter()
                    .map(|helper| (&helper.slot, &helper.contents)),
            );
        for (slot, contents) in records {
            let package = root.join(slot);
            for name in contents.keys() {
                if folded(name) != want {
                    continue;
                }
                if let Ok(Some(mut file)) = files::kept(&package, name)
                    && hash_file(&mut file).is_ok_and(|hash| hash == *actual)
                {
                    return true;
                }
            }
        }
        false
    }

    fn hash_existing(&self, path: &Path, shown: &Path) -> Result<Sha256, Error> {
        let mut file =
            files::patient(path, || File::open(path)).map_err(|error| game_error(shown, error))?;
        if !file
            .metadata()
            .map_err(|error| game_error(shown, error))?
            .is_file()
        {
            return Err(game_error(
                shown,
                io::Error::new(ErrorKind::InvalidData, "not a regular file"),
            ));
        }
        hash_file(&mut file).map_err(|error| game_error(shown, error))
    }

    fn hash_source(&self, path: &Path) -> Result<Sha256, Error> {
        let mut file = open_own(path).map_err(|error| game_error(path, error))?;
        hash_file(&mut file).map_err(|error| game_error(path, error))
    }

    /// Moves a changed file to its mod's own place: another mod's file comes here.
    fn keep(&mut self, path: &Path, key: &str, whose: Owner) -> Result<(), Error> {
        let shown = self.at_key(key);
        let kept = self.game_path.join(KEPT);
        // The game never ran with a mod that is still new: this is a copy a cut start left, and a
        // folder for it would end its being new.
        if whose.code.is_some() && !self.kept(whose).is_dir() {
            return self.move_aside(path, &shown);
        }
        let owner = kept_folder(&kept, whose)?;
        let target_parent = match parent(&owner, key) {
            // A file that waits has the name of a folder on the way: the changed file is set aside.
            Err(Error::GameFile { source, .. }) if source.kind() == ErrorKind::NotADirectory => {
                return self.move_aside(path, &shown);
            }
            other => other?,
        };
        let name = Path::new(key).file_name().ok_or(Error::Path)?;
        let target = target_parent.join(name);
        // The checksums in its path can take it past 260 units, which std's rename gets along with.
        match fs::symlink_metadata(&target) {
            Ok(_) => return self.move_aside(path, &shown),
            Err(error) if files::is_gone(&error) => {}
            Err(error) => return Err(game_error(&target, error)),
        }
        files::patient(path, || fs::rename(path, &target))
            .map_err(|error| game_error(&kept, error))?;
        step(Step::Written, &shown)
    }

    /// Where the waiting files of `whose` lie, below the folder for all of them.
    fn kept(&self, whose: Owner) -> PathBuf {
        self.game_path.join(KEPT).join(whose.folder())
    }

    /// The waiting file of this mod, under whatever letters it has there. A link on the way is
    /// refused by its path.
    fn own_waiting(&self, key: &str, whose: Owner) -> Result<Option<PathBuf>, Error> {
        let mut folder = self.game_path.join(KEPT);
        let mut levels = vec![folder.clone()];
        for part in whose.folder().components() {
            folder.push(part);
            levels.push(folder.clone());
        }
        for level in levels {
            match fs::symlink_metadata(&level) {
                Err(error) if files::is_gone(&error) => return Ok(None),
                Err(error) => return Err(game_error(&level, error)),
                Ok(found) if found.file_type().is_symlink() => return Err(Error::Linked(level)),
                Ok(found) if !found.is_dir() => return Ok(None),
                Ok(_) => {}
            }
        }
        self.waiting(&folder, key)
    }

    /// The file below `dir` that waits for `key`. Other mods and older versions can have named it
    /// and each folder on the way in other letters: what fits exactly is looked into first, then
    /// the others. A link on the way is refused by its path.
    fn waiting(&self, dir: &Path, key: &str) -> Result<Option<PathBuf>, Error> {
        let (part, rest) = match key.split_once('/') {
            Some((part, rest)) => (part, Some(rest)),
            None => (key, None),
        };
        match fs::symlink_metadata(dir) {
            Err(error) if files::is_gone(&error) => return Ok(None),
            Err(error) => return Err(game_error(dir, error)),
            Ok(found) if found.file_type().is_symlink() => {
                return Err(Error::Linked(dir.to_owned()));
            }
            Ok(found) if !found.is_dir() => return Ok(None),
            Ok(_) => {}
        }
        let mut names: Vec<String> = Vec::new();
        for entry in fs::read_dir(dir).map_err(|error| game_error(dir, error))? {
            let entry = entry.map_err(|error| game_error(dir, error))?;
            if let Some(name) = entry.file_name().to_str()
                && folded(name) == folded(part)
            {
                names.push(name.to_owned());
            }
        }
        names.sort_unstable();
        names.sort_by_key(|name| name.as_str() != part);
        for name in names {
            let path = dir.join(&name);
            let found = match fs::symlink_metadata(&path) {
                Err(error) if files::is_gone(&error) => continue,
                Err(error) => return Err(game_error(&path, error)),
                Ok(found) => found,
            };
            let Some(rest) = rest else {
                if found.is_file() {
                    return Ok(Some(path));
                }
                continue;
            };
            if found.file_type().is_symlink() {
                return Err(Error::Linked(path));
            }
            if found.is_dir()
                && let Some(file) = self.waiting(&path, rest)?
            {
                return Ok(Some(file));
            }
        }
        Ok(None)
    }

    /// The file a new local mod starts with a copy of: the one that waits for `key` of another mod
    /// with the same code, of several the one changed last.
    fn inherited(&self, key: &str, whose: Owner) -> Result<Option<PathBuf>, Error> {
        let kept = self.kept(whose);
        let Some(others) = kept.parent() else {
            return Ok(None);
        };
        if whose.code.is_none() || kept.is_dir() {
            return Ok(None);
        }
        let mut last = None;
        for other in self.entries(others)? {
            if let Some(file) = self.waiting(&other.path(), key)? {
                let changed = files::patient(&file, || fs::symlink_metadata(&file))
                    .and_then(|meta| meta.modified());
                last = last.max(Some((changed.map_err(|e| game_error(&file, e))?, file)));
            }
        }
        Ok(last.map(|(_, file)| file))
    }

    /// The entries of a folder of waiting files, none when no folder is there.
    fn entries(&self, dir: &Path) -> Result<Vec<fs::DirEntry>, Error> {
        match fs::read_dir(dir).and_then(Iterator::collect) {
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                Ok(Vec::new())
            }
            entries => entries.map_err(|error| game_error(dir, error)),
        }
    }

    /// Puts a mod's kept file back, or a copy of the one it inherits. The record names its mod
    /// before the file is there, and no bytes of ours, so it counts as changed.
    fn bring_back(&mut self, key: &str, whose: Owner) -> Result<bool, Error> {
        let own = self.own_waiting(key, whose)?;
        let inherits = own.is_none();
        let Some(from) = own.map_or_else(|| self.inherited(key, whose), |own| Ok(Some(own)))?
        else {
            return Ok(false);
        };
        let shown = self.at_key(key);
        let target_parent = parent(&self.mods_path, key)?;
        let leaf = Path::new(key).file_name().ok_or(Error::Path)?.to_owned();
        let target = target_parent.join(&leaf);
        if inherits {
            self.write_temp(&from, &shown)?;
        }
        // An unchanged copy of another mod can still lie here.
        match files::patient(&target, || fs::remove_file(&target)) {
            Ok(()) => {}
            Err(error) if files::is_gone(&error) => {}
            Err(error) => return Err(game_error(&shown, error)),
        }
        step(Step::Prepared, &shown)?;
        if self.record.set(key, Vec::new()) {
            self.dirty = true;
        }
        if self.record.set_whose(key, whose) {
            self.dirty = true;
        }
        self.save()?;
        step(Step::Marked, &shown)?;
        if inherits {
            let writing = self.writing.clone();
            files::patient(&target, || fs::rename(&writing, &target))
                .map_err(|error| game_error(&shown, error))?;
        } else {
            files::patient(&from, || fs::rename(&from, &target))
                .map_err(|error| game_error(&shown, error))?;
            // The folders it left in `mods-windows-kept` are of no use to it now.
            let kept = self.kept(whose);
            let mut left = from.parent().map(Path::to_owned);
            while let Some(folder) = left {
                if folder == kept || fs::remove_dir(&folder).is_err() {
                    break;
                }
                left = folder.parent().map(Path::to_owned);
            }
        }
        step(Step::Written, &shown)?;
        Ok(true)
    }

    fn put_copy(
        &mut self,
        key: &str,
        source: &Path,
        old: Option<&Vec<Sha256>>,
        whose: Owner,
    ) -> Result<(), Error> {
        let shown = self.at_key(key);
        let target_parent = parent(&self.mods_path, key)?;
        let leaf = Path::new(key).file_name().ok_or(Error::Path)?.to_owned();
        self.write_temp(source, &shown)?;
        step(Step::Prepared, &shown)?;
        let hash = self
            .hash_temp()
            .map_err(|error| game_error(&shown, error))?;
        let mut list = old.cloned().unwrap_or_default();
        if !list.contains(&hash) {
            list.push(hash);
        }
        if self.record.set(key, list) {
            self.dirty = true;
        }
        if self.record.set_whose(key, whose) {
            self.dirty = true;
        }
        self.save()?;
        step(Step::Marked, &shown)?;
        let target = target_parent.join(&leaf);
        let writing = self.writing.clone();
        files::patient(&target, || fs::rename(&writing, &target))
            .map_err(|error| game_error(&shown, error))?;
        step(Step::Written, &shown)?;
        if self.record.set(key, vec![hash]) {
            self.dirty = true;
        }
        self.save()?;
        step(Step::Done, &shown)
    }

    fn hash_temp(&self) -> io::Result<Sha256> {
        let mut file = open_own(&self.writing)?;
        hash_file(&mut file)
    }

    fn write_temp(&mut self, source: &Path, shown: &Path) -> Result<(), Error> {
        self.unlink_writing()?;
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.writing)
            .map_err(|error| game_error(shown, error))?;
        let mut input = open_own(source).map_err(|error| game_error(source, error))?;
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let count = match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(game_error(source, error)),
            };
            out.write_all(&buffer[..count])
                .map_err(|error| game_error(shown, error))?;
        }
        fetch::flush_file(&out, &self.writing).map_err(|error| game_error(shown, error))?;
        Ok(())
    }

    fn move_aside(&mut self, path: &Path, shown: &Path) -> Result<(), Error> {
        set_aside(&self.game_path, path)?;
        step(Step::Written, shown)
    }

    fn drop_key(&mut self, key: &str) -> bool {
        if self.record.drop_key(key) {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    fn save(&mut self) -> Result<(), Error> {
        if !self.dirty {
            return Ok(());
        }
        let files = &self.record.files;
        self.record
            .whose
            .retain(|key, _| files.keys().any(|known| folded(known) == folded(key)));
        self.tools.check()?;
        let store = self.tools.store();
        drop(files::directory(&store).map_err(|error| game_error(&store, error))?);
        if self.record.files.is_empty() {
            if self.has_record {
                match files::patient(&self.record_path, || fs::remove_file(&self.record_path)) {
                    Ok(()) => {}
                    Err(error) if files::is_gone(&error) => {}
                    Err(error) => return Err(game_error(&self.record_path, error)),
                }
                self.has_record = false;
            }
        } else {
            let bytes = serde_json::to_vec(&self.record)
                .map_err(io::Error::from)
                .map_err(|error| game_error(&self.record_path, error))?;
            let writing = store.join(RECORD_WRITING);
            if let Err(_leftover) = fs::remove_file(&writing) {}
            let mut temp = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&writing)
                .map_err(|error| game_error(&writing, error))?;
            temp.write_all(&bytes)
                .map_err(|error| game_error(&writing, error))?;
            fetch::flush_file(&temp, &writing).map_err(|error| game_error(&writing, error))?;
            files::patient(&self.record_path, || {
                fs::rename(&writing, &self.record_path)
            })
            .map_err(|error| game_error(&self.record_path, error))?;
            self.has_record = true;
        }
        self.dirty = false;
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod fault {
    use std::cell::{Cell, RefCell};
    use std::io;

    thread_local! {
        static STOP: RefCell<Option<(String, usize)>> = const { RefCell::new(None) };
        static FULL: Cell<Option<&'static str>> = const { Cell::new(None) };
    }

    /// Ends the process when it reaches the step called `name` for the `time`th time.
    pub(in crate::engine::mods) fn stop_at(name: String, time: usize) {
        STOP.set(Some((name, time)));
    }

    /// Fails the step called `name` once, as a full disk does.
    pub(in crate::engine::mods) fn fail_at(name: &'static str) {
        FULL.set(Some(name));
    }

    pub(super) fn point(name: &str) -> io::Result<()> {
        stop(name);
        if FULL.get() == Some(name) {
            FULL.set(None);
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    }

    fn stop(name: &str) {
        let is_now = STOP.with_borrow_mut(|stop| match stop {
            Some((step, left)) if step.as_str() == name => {
                *left -= 1;
                *left == 0
            }
            _ => false,
        });
        if is_now {
            #[expect(clippy::exit, reason = "the child must not run cleanup destructors")]
            std::process::exit(73);
        }
    }
}
