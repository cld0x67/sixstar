//! `game/mods` in the data folder, where the game loads mods and may write. Each start brings it
//! in line with the enabled mods, keeping what the game or the person changed.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, ResolveFlags, openat2, readlinkat, renameat,
    renameat_with, statat, symlinkat, unlinkat,
};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use super::super::fetch::{Hasher, Sha256};
use super::{Error, Tools, files, folded, transaction};

const GAME: &str = "game";
const MODS: &str = "mods";
const SET_ASIDE: &str = "mods-set-aside";
/// The changed files of a mod whose place another mod's file has now.
const KEPT: &str = "mods-kept";
const RECORD: &str = "game-mods.json";
const RECORD_WRITING: &str = ".game-mods-writing";
const WRITING: &str = ".sixstar-mods-writing";
const FORMAT: u32 = 1;
const LIMIT: u64 = 8 << 20;
const ENTRIES: usize = 65_536;
const RESOLVE: ResolveFlags = ResolveFlags::BENEATH.union(ResolveFlags::NO_SYMLINKS);

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
enum Put {
    Copy(Vec<Sha256>),
    Link(Vec<PathBuf>),
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Record {
    format: u32,
    files: BTreeMap<String, Put>,
    /// Whose copy each file is.
    #[serde(default)]
    whose: BTreeMap<String, Sha256>,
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
    fn read(path: &Path) -> (Self, bool) {
        let exists = fs::symlink_metadata(path).is_ok();
        let parsed = files::open_own(path).ok().and_then(|file| {
            let mut bytes = Vec::new();
            file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
            if bytes.len() as u64 > LIMIT {
                return None;
            }
            let record: Self = serde_json::from_slice(&bytes).ok()?;
            (record.format == FORMAT && record.files.keys().all(|key| files::path(key).is_ok()))
                .then_some(record)
        });
        (parsed.unwrap_or_default(), exists)
    }
}

#[derive(Clone)]
enum Desired {
    Copy(PathBuf, Sha256),
    Link(PathBuf),
}

/// The local mods' owner hashes before and after their code files named them.
type Owners = Vec<(Sha256, Sha256)>;

/// Whether SixStar left a record of what it put into `game/mods`.
pub(crate) fn has_record(tools: &Tools) -> bool {
    fs::symlink_metadata(tools.store().join(RECORD)).is_ok()
}

/// Brings `game/mods` in line with the enabled mods, and with the build's own `mods` when a mod
/// of the Mods page is on.
pub(crate) fn sync(
    tools: &Tools,
    root: &Path,
    executable: &Path,
    any_on: bool,
) -> Result<(), Error> {
    tools.check()?;
    if let Ok(dir) = files::directory(&tools.store()) {
        let _ = unlinkat(&dir, RECORD_WRITING, AtFlags::empty());
    }
    let (desired, aliases) = desired(tools, root, executable, any_on)?;
    let game_path = tools.data().join(GAME);
    match fs::DirBuilder::new().create(&game_path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(source) => return Err(game_error(&game_path, source)),
    }
    let game_dir = files::directory(&game_path).map_err(Error::from)?;
    let record_path = tools.store().join(RECORD);
    let (record, has_record) = Record::read(&record_path);
    let mut sync = Sync {
        tools,
        game_dir,
        game_path: game_path.clone(),
        mods_path: game_path.join(MODS),
        aside: None,
        record,
        record_path,
        has_record,
        dirty: false,
        seen: HashSet::new(),
        desired,
    };
    sync.migrate(&aliases)?;
    sync.run()?;
    tools.check()?;
    Ok(())
}

fn desired(
    tools: &Tools,
    root: &Path,
    executable: &Path,
    any_on: bool,
) -> Result<(BTreeMap<String, Desired>, Owners), Error> {
    let store = transaction::read(tools)?;
    // A local mod was known by its name before it was known by its code files.
    let aliases: Owners = store
        .installed
        .iter()
        .filter(|item| item.is_local())
        .map(|item| (hash_name("local", item.name()), local_whose(item)))
        .collect();
    let mut out = BTreeMap::new();
    if !any_on {
        return Ok((out, aliases));
    }
    let active = super::active_path(tools);
    for (name, target) in transaction::links(&store) {
        let path = active.join(name);
        let parent = path.parent().ok_or(Error::Path)?;
        let mut source = parent.to_owned();
        for part in target.components() {
            match part {
                std::path::Component::ParentDir => {
                    source.pop();
                }
                std::path::Component::Normal(part) => source.push(part),
                std::path::Component::CurDir => {}
                _ => return Err(Error::Path),
            }
        }
        let whose = whose(&store, &target);
        insert(&mut out, name.to_owned(), source, whose)?;
    }
    for (name, source) in own_files(root, executable)? {
        insert(&mut out, name, source, hash_name("build", ""))?;
    }
    Ok((out, aliases))
}

/// The mod or helper a link of the loading view leads to, the same after an update.
fn whose(store: &super::Store, target: &Path) -> Sha256 {
    let lies_in = |slot: &str| target.components().any(|part| part.as_os_str() == slot);
    match store.installed.iter().find(|item| lies_in(&item.slot)) {
        Some(item) => match item.id() {
            Some(id) => hash_name("listed", id),
            None => local_whose(item),
        },
        None => hash_name("helper", ""),
    }
}

/// A local mod's identity: the names of its top-level `.asi` files, folded and sorted, or of its
/// `.dll` files when it has none, so a next version in another folder keeps its settings.
fn local_whose(item: &super::Installed) -> Sha256 {
    let top: Vec<&str> = item
        .contents
        .keys()
        .map(String::as_str)
        .filter(|name| !name.contains('/'))
        .collect();
    let pick = |ending: &[u8]| -> Vec<String> {
        let mut found: Vec<String> = top
            .iter()
            .filter(|name| ends_with(name.as_bytes(), ending))
            .map(|name| folded(name))
            .collect();
        found.sort_unstable();
        found
    };
    let asi = pick(b".asi");
    let names = if asi.is_empty() { pick(b".dll") } else { asi };
    hash_name("local", &names.join("\n"))
}

fn hash_name(kind: &str, name: &str) -> Sha256 {
    let mut hash = Hasher::new();
    hash.update(kind.as_bytes());
    hash.update(&[0]);
    hash.update(name.as_bytes());
    hash.finish()
}

fn insert(
    out: &mut BTreeMap<String, Desired>,
    name: String,
    source: PathBuf,
    whose: Sha256,
) -> Result<(), Error> {
    if out.contains_key(&name) {
        return Err(Error::BuildConflict(name));
    }
    files::path(&name)?;
    let value = if is_code(OsStr::new(&name)) {
        Desired::Link(source)
    } else {
        Desired::Copy(source, whose)
    };
    out.insert(name, value);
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
        let mods = folder.join(MODS);
        let meta = match fs::symlink_metadata(&mods) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            other => other.map_err(Error::from)?,
        };
        if !meta.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&mods).map_err(Error::from)? {
            let entry = entry.map_err(Error::from)?;
            let name = entry.file_name();
            let key = name.to_str().ok_or(Error::Path)?;
            if !taken.insert(folded(key)) && folder != root {
                continue;
            }
            walk_own(&entry.path(), key, &mut out)?;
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
        let mut count = 0;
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
        files::path(relative)?;
        out.insert(relative.to_owned(), path.to_owned());
    } else {
        return Err(Error::Path);
    }
    Ok(())
}

fn ends_with(bytes: &[u8], ending: &[u8]) -> bool {
    bytes.len() >= ending.len() && bytes[bytes.len() - ending.len()..].eq_ignore_ascii_case(ending)
}

fn is_code(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    ends_with(bytes, b".dll") || ends_with(bytes, b".asi")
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
    use super::publish::fault::{self, Point};
    let point = match step {
        Step::Prepared => Point::GamePrepared,
        Step::Marked => Point::GameMarked,
        Step::Written => Point::GameWritten,
        Step::Done => Point::GameDone,
    };
    fault::point(point).map_err(|source| game_error(path, source))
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
    if matches!(
        source.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    ) {
        Error::Space(path.to_owned())
    } else {
        Error::GameFile {
            path: path.to_owned(),
            source,
        }
    }
}

fn open_at(parent: &File, name: &OsStr, flags: OFlags) -> io::Result<File> {
    let fd = openat2(
        parent,
        name,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        RESOLVE,
    )?;
    Ok(File::from(fd))
}

fn open_dir(parent: &File, name: &OsStr) -> io::Result<File> {
    open_at(parent, name, OFlags::DIRECTORY | OFlags::RDONLY)
}

fn open_plain(parent: &File, name: &OsStr) -> io::Result<File> {
    let file = open_at(
        parent,
        name,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY,
    )?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ))
    }
}

/// Renames to a name nothing has. A drive can lack the flag for that; the game lock keeps the other
/// launchers out between the look and the rename.
fn rename_new(from: &File, old: &OsStr, to: &File, new: &OsStr) -> Result<(), Errno> {
    let rename = || renameat_with(from, old, to, new, RenameFlags::NOREPLACE);
    #[cfg(test)]
    let rename = || {
        super::publish::fault::attempt(RenameFlags::NOREPLACE)?;
        rename()
    };
    match rename() {
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {
            match statat(to, new, AtFlags::SYMLINK_NOFOLLOW) {
                Err(Errno::NOENT) => renameat(from, old, to, new),
                Err(error) => Err(error),
                Ok(_) => Err(Errno::EXIST),
            }
        }
        done => done,
    }
}

fn unlink_temp(dir: &File) -> io::Result<()> {
    match unlinkat(dir, WRITING, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

struct Sync<'a> {
    tools: &'a Tools,
    game_dir: File,
    game_path: PathBuf,
    mods_path: PathBuf,
    aside: Option<File>,
    record: Record,
    record_path: PathBuf,
    has_record: bool,
    dirty: bool,
    seen: HashSet<String>,
    desired: BTreeMap<String, Desired>,
}

impl Sync<'_> {
    fn err(&self, path: &Path, source: io::Error) -> Error {
        game_error(path, source)
    }

    /// Gives the waiting files and the record a local mod's old name back under its identity of
    /// `.asi` or `.dll` names, so that a record written before keeps its files with their mod.
    fn migrate(&mut self, aliases: &Owners) -> Result<(), Error> {
        let kept = self.game_path.join(KEPT);
        let mut renamed = false;
        let mut changed = false;
        for (old, new) in aliases {
            if old == new {
                continue;
            }
            let (from, to) = (kept.join(old.to_string()), kept.join(new.to_string()));
            match fs::symlink_metadata(&from) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(self.err(&from, error)),
                Ok(meta) if !meta.is_dir() => {}
                Ok(_) if fs::symlink_metadata(&to).is_ok() => {}
                Ok(_) => {
                    fs::rename(&from, &to).map_err(|error| self.err(&from, error))?;
                    renamed = true;
                }
            }
            for owner in self.record.whose.values_mut() {
                if *owner == *old {
                    *owner = *new;
                    changed = true;
                }
            }
        }
        if renamed {
            files::directory(&kept)
                .and_then(|dir| dir.sync_all())
                .map_err(|error| self.err(&kept, error))?;
        }
        self.dirty |= changed;
        Ok(())
    }

    fn run(&mut self) -> Result<(), Error> {
        unlink_temp(&self.game_dir).map_err(|error| self.err(&self.game_path, error))?;
        let mut exists = false;
        match statat(&self.game_dir, MODS, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => {}
            Ok(stat) => match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => exists = true,
                FileType::Symlink => {
                    let game = self.game_path.clone();
                    let dir = self
                        .game_dir
                        .try_clone()
                        .map_err(|error| game_error(&game, error))?;
                    let shown = self.mods_path.clone();
                    self.move_aside(&dir, OsStr::new(MODS), &shown)?;
                }
                _ => return Err(Error::Stray(self.mods_path.clone())),
            },
            Err(error) => return Err(self.err(&self.mods_path, error.into())),
        }
        if !exists && !self.desired.is_empty() {
            rustix::fs::mkdirat(&self.game_dir, MODS, Mode::from_bits_truncate(0o755))
                .map_err(|error| self.err(&self.mods_path, error.into()))?;
            exists = true;
        }
        if exists {
            let dir = open_dir(&self.game_dir, OsStr::new(MODS))
                .map_err(|error| self.err(&self.mods_path, error))?;
            let desired = std::mem::take(&mut self.desired);
            let spelled = desired.keys().try_for_each(|key| self.respell(&dir, key));
            self.desired = desired;
            spelled?;
            self.visit(&dir, Some(""))?;
        }
        let missing = std::mem::take(&mut self.desired);
        for (key, want) in missing {
            self.seen.insert(key.clone());
            self.install(&key, want)?;
        }
        let stale: Vec<String> = self
            .record
            .files
            .keys()
            .filter(|key| !self.seen.contains(*key))
            .cloned()
            .collect();
        for key in stale {
            self.record.files.remove(&key);
            self.dirty = true;
        }
        self.save()
    }

    /// Gives an entry the letters a mod names it in now. The game finds it under either spelling,
    /// and takes the one that fits exactly when both are there.
    fn respell(&mut self, root: &File, key: &str) -> Result<(), Error> {
        let mut dir = root.try_clone().map_err(|e| self.err(&self.mods_path, e))?;
        let mut at = 0;
        for part in key.split('/') {
            let end = at + part.len();
            let shown = self.mods_path.join(&key[..end]);
            match statat(&dir, part, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(_) => {}
                Err(Errno::NOENT) => {
                    let Some(other) = self.other_letters(&dir, part, &key[..at])? else {
                        break;
                    };
                    // The record knows both spellings before the entry gets the new one.
                    let old = format!("{}{other}", &key[..at]);
                    let moved: Vec<(String, String, Put)> = self
                        .record
                        .files
                        .iter()
                        .filter_map(|(name, put)| {
                            let rest = name.strip_prefix(&old)?;
                            (rest.is_empty() || rest.starts_with('/')).then(|| {
                                (name.clone(), format!("{}{rest}", &key[..end]), put.clone())
                            })
                        })
                        .collect();
                    for (before, name, put) in moved {
                        self.set(&name, &put);
                        if let Some(whose) = self.record.whose.get(&before).copied() {
                            self.record.whose.insert(name, whose);
                        }
                    }
                    self.save()?;
                    step(Step::Marked, &shown)?;
                    rename_new(&dir, OsStr::new(&other), &dir, OsStr::new(part))
                        .map_err(|e| self.err(&shown, e.into()))?;
                    dir.sync_all().map_err(|e| self.err(&shown, e))?;
                    step(Step::Written, &shown)?;
                }
                Err(error) => return Err(self.err(&shown, error.into())),
            }
            let Ok(next) = open_dir(&dir, OsStr::new(part)) else {
                break;
            };
            dir = next;
            at = end + 1;
        }
        Ok(())
    }

    /// An entry whose name differs from `part` in case alone. One the record knows below `above`
    /// stands before one the game made.
    fn other_letters(&self, dir: &File, part: &str, above: &str) -> Result<Option<String>, Error> {
        let mut found = None;
        for entry in Dir::read_from(dir).map_err(|e| self.err(&self.mods_path, e.into()))? {
            let entry = entry.map_err(|e| self.err(&self.mods_path, e.into()))?;
            if let Ok(name) = entry.file_name().to_str()
                && folded(name) == folded(part)
            {
                let path = format!("{above}{name}");
                let known = self.record.files.keys().any(|key| {
                    key.strip_prefix(&path)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                });
                if known {
                    return Ok(Some(name.to_owned()));
                }
                found = Some(name.to_owned());
            }
        }
        Ok(found)
    }

    /// The path of a waiting file as it is spelled below `kept`: another mod or an older version
    /// can have named it in other letters.
    fn waiting(&self, kept: &Path, key: &str) -> Result<Option<String>, Error> {
        let mut dir = match files::directory(kept) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other.map_err(|e| self.err(kept, e))?,
        };
        let mut found = String::new();
        let mut parts = key.split('/').peekable();
        while let Some(part) = parts.next() {
            let name = match statat(&dir, part, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(_) => part.to_owned(),
                Err(Errno::NOENT) => match self.other_letters(&dir, part, &found)? {
                    Some(name) => name,
                    None => return Ok(None),
                },
                Err(error) => return Err(self.err(kept, error.into())),
            };
            found.push_str(&name);
            if parts.peek().is_some() {
                let Ok(next) = open_dir(&dir, OsStr::new(&name)) else {
                    return Ok(None);
                };
                dir = next;
                found.push('/');
            }
        }
        Ok(Some(found))
    }

    fn visit(&mut self, dir: &File, rel: Option<&str>) -> Result<(), Error> {
        let mut names = Vec::new();
        for entry in Dir::read_from(dir).map_err(|e| self.err(&self.mods_path, e.into()))? {
            let entry = entry.map_err(|e| self.err(&self.mods_path, e.into()))?;
            let bytes = entry.file_name().to_bytes();
            if bytes == b"." || bytes == b".." {
                continue;
            }
            if names.len() == ENTRIES {
                return Err(Error::Limit);
            }
            names.push(OsString::from_vec(bytes.to_vec()));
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
            let shown = key
                .as_deref()
                .map_or_else(|| self.mods_path.clone(), |key| self.mods_path.join(key));
            let stat = match statat(dir, &name, AtFlags::SYMLINK_NOFOLLOW) {
                Err(Errno::NOENT) => continue,
                Err(error) => return Err(self.err(&shown, error.into())),
                Ok(stat) => stat,
            };
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => {
                    if let Some(key) = &key
                        && self.record.files.remove(key).is_some()
                    {
                        self.dirty = true;
                    }
                    let sub = match open_dir(dir, &name) {
                        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                        other => other.map_err(|error| self.err(&shown, error))?,
                    };
                    self.visit(&sub, key.as_deref())?;
                    // SixStar's own files have left it by now. A folder with anything else stays.
                    if let Some(key) = key {
                        let below = key
                            .match_indices('/')
                            .any(|(at, _)| self.desired.contains_key(&key[..at]));
                        let wanted = self.desired.contains_key(&key);
                        if (wanted || below)
                            && unlinkat(dir, &name, AtFlags::REMOVEDIR).is_err()
                            && wanted
                        {
                            return Err(Error::Stray(shown));
                        }
                    }
                }
                FileType::Symlink => self.symlink(dir, &name, key)?,
                FileType::RegularFile => self.regular(dir, &name, key)?,
                _ => {
                    if let Some(key) = &key {
                        self.seen.insert(key.clone());
                    }
                    if is_code(&name) {
                        self.move_aside(dir, &name, &shown)?;
                        if let Some(key) = &key {
                            self.drop_key(key);
                            self.save()?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn symlink(&mut self, dir: &File, name: &OsStr, key: Option<String>) -> Result<(), Error> {
        let target =
            readlinkat(dir, name, Vec::new()).map_err(|e| self.err(&self.mods_path, e.into()))?;
        let target = PathBuf::from(OsString::from_vec(target.into_bytes()));
        let Some(key) = key else {
            let shown = self
                .mods_path
                .join(String::from_utf8_lossy(name.as_bytes()).as_ref());
            self.move_aside(dir, name, &shown)?;
            return Ok(());
        };
        self.seen.insert(key.clone());
        let shown = self.mods_path.join(&key);
        match self.desired.get(&key).cloned() {
            Some(Desired::Link(want)) => {
                self.desired.remove(&key);
                if target == want {
                    let mut list = link_list(self.record.files.get(&key));
                    if !list.contains(&want) {
                        list.push(want.clone());
                    }
                    self.set(&key, &Put::Link(list));
                    self.save()
                } else if let Some(Put::Link(list)) = self.record.files.get(&key).cloned()
                    && list.iter().any(|known| known == &target)
                {
                    {
                        let old = Put::Link(list);
                        self.put_link(&key, &want, Some(&old))
                    }
                } else {
                    self.move_aside(dir, name, &shown)?;
                    self.drop_key(&key);
                    self.save()?;
                    self.put_link(&key, &want, None)
                }
            }
            Some(Desired::Copy(source, whose)) => {
                self.desired.remove(&key);
                self.move_aside(dir, name, &shown)?;
                self.drop_key(&key);
                self.save()?;
                self.install(&key, Desired::Copy(source, whose))
            }
            None => {
                let owned = matches!(
                    self.record.files.get(&key),
                    Some(Put::Link(list)) if list.iter().any(|known| known == &target)
                );
                if owned {
                    unlinkat(dir, name, AtFlags::empty())
                        .map_err(|e| self.err(&shown, e.into()))?;
                    dir.sync_all().map_err(|e| self.err(&shown, e))?;
                    step(Step::Written, &shown)?;
                    self.drop_key(&key);
                    self.save()?;
                    step(Step::Done, &shown)
                } else {
                    self.move_aside(dir, name, &shown)?;
                    self.drop_key(&key);
                    self.save()
                }
            }
        }
    }

    fn regular(&mut self, dir: &File, name: &OsStr, key: Option<String>) -> Result<(), Error> {
        let Some(key) = key else {
            let shown = self
                .mods_path
                .join(String::from_utf8_lossy(name.as_bytes()).as_ref());
            if is_code(name) {
                self.move_aside(dir, name, &shown)?;
            }
            return Ok(());
        };
        self.seen.insert(key.clone());
        let shown = self.mods_path.join(&key);
        match self.desired.get(&key).cloned() {
            Some(Desired::Link(want)) => {
                self.desired.remove(&key);
                self.move_aside(dir, name, &shown)?;
                self.drop_key(&key);
                self.save()?;
                self.put_link(&key, &want, None)
            }
            Some(Desired::Copy(source, whose)) => {
                self.desired.remove(&key);
                let actual = hash_child(dir, name).map_err(|e| self.err(&shown, e))?;
                let owned = matches!(
                    self.record.files.get(&key),
                    Some(Put::Copy(list)) if list.contains(&actual)
                );
                let before = self.record.whose.get(&key).copied();
                if let Some(before) = before.filter(|before| *before != whose) {
                    if !owned {
                        self.keep(dir, name, &key, before)?;
                    }
                    return self.install(&key, Desired::Copy(source, whose));
                }
                if owned {
                    let wanted = hash_source(&source).map_err(|e| self.err(&source, e))?;
                    if wanted == actual {
                        self.set(&key, &Put::Copy(vec![actual]));
                        self.save()
                    } else {
                        let old = self.record.files.get(&key).cloned();
                        self.put_copy(&key, &source, old.as_ref())
                    }
                } else {
                    Ok(())
                }
            }
            None => {
                if is_code(name) {
                    self.move_aside(dir, name, &shown)?;
                    self.drop_key(&key);
                    self.save()
                } else {
                    let actual = hash_child(dir, name).map_err(|e| self.err(&shown, e))?;
                    let owned = matches!(
                        self.record.files.get(&key),
                        Some(Put::Copy(list)) if list.contains(&actual)
                    );
                    if owned {
                        unlinkat(dir, name, AtFlags::empty())
                            .map_err(|e| self.err(&shown, e.into()))?;
                        dir.sync_all().map_err(|e| self.err(&shown, e))?;
                        step(Step::Written, &shown)?;
                        self.drop_key(&key);
                        self.save()?;
                        step(Step::Done, &shown)
                    } else {
                        Ok(())
                    }
                }
            }
        }
    }

    fn install(&mut self, key: &str, want: Desired) -> Result<(), Error> {
        match want {
            Desired::Copy(source, whose) => {
                self.record.whose.insert(key.to_owned(), whose);
                self.dirty = true;
                if self.bring_back(key, whose)? {
                    return Ok(());
                }
                let old = self.record.files.get(key).cloned();
                self.put_copy(key, &source, old.as_ref())
            }
            Desired::Link(target) => {
                let old = self.record.files.get(key).cloned();
                self.put_link(key, &target, old.as_ref())
            }
        }
    }

    fn kept(&self, whose: Sha256) -> PathBuf {
        self.game_path.join(KEPT).join(whose.to_string())
    }

    /// Moves a changed file to its mod's own place: another mod's file comes here.
    fn keep(&mut self, dir: &File, name: &OsStr, key: &str, whose: Sha256) -> Result<(), Error> {
        let shown = self.mods_path.join(key);
        let kept = self.kept(whose);
        fs::create_dir_all(&kept).map_err(|e| self.err(&kept, e))?;
        let parent = match files::parent(&kept, key) {
            // A file that waits has the name of a folder on the way.
            Err(Error::File(error)) if error.kind() == io::ErrorKind::NotADirectory => {
                return self.move_aside(dir, name, &shown);
            }
            other => other?,
        };
        match rename_new(dir, name, &parent, name) {
            Ok(()) => {}
            Err(Errno::EXIST) => return self.move_aside(dir, name, &shown),
            Err(error) => return Err(self.err(&kept, error.into())),
        }
        parent.sync_all().map_err(|e| self.err(&kept, e))?;
        dir.sync_all().map_err(|e| self.err(&shown, e))?;
        step(Step::Written, &shown)
    }

    /// Puts a mod's kept file back. The record names its mod before the file is there, and no
    /// bytes of ours, so it counts as changed.
    fn bring_back(&mut self, key: &str, whose: Sha256) -> Result<bool, Error> {
        let shown = self.mods_path.join(key);
        let kept = self.kept(whose);
        let Some(waits) = self.waiting(&kept, key)? else {
            return Ok(false);
        };
        let meta = fs::symlink_metadata(kept.join(&waits)).map_err(|e| self.err(&kept, e))?;
        if !meta.is_file() {
            return Ok(false);
        }
        let from = files::parent(&kept, &waits)?;
        let old = Path::new(&waits).file_name().ok_or(Error::Path)?;
        let to = files::parent(&self.mods_path, key)?;
        let leaf = Path::new(key).file_name().ok_or(Error::Path)?;
        // An unchanged copy of another mod can still lie here.
        match unlinkat(&to, leaf, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => {}
            Err(error) => return Err(self.err(&shown, error.into())),
        }
        step(Step::Prepared, &shown)?;
        self.set(key, &Put::Copy(Vec::new()));
        self.save()?;
        step(Step::Marked, &shown)?;
        renameat(&from, old, &to, leaf).map_err(|e| self.err(&shown, e.into()))?;
        to.sync_all().map_err(|e| self.err(&shown, e))?;
        from.sync_all().map_err(|e| self.err(&kept, e))?;
        // The folder it left in `mods-kept` is of no use to it now.
        if let Some(parent) = Path::new(&waits).parent()
            && !parent.as_os_str().is_empty()
        {
            let mut left = kept.join(parent);
            while left != kept && fs::remove_dir(&left).is_ok() {
                let Some(parent) = left.parent() else { break };
                left = parent.to_owned();
            }
        }
        step(Step::Written, &shown)?;
        Ok(true)
    }

    fn put_copy(&mut self, key: &str, source: &Path, old: Option<&Put>) -> Result<(), Error> {
        let shown = self.mods_path.join(key);
        let parent = files::parent(&self.mods_path, key).map_err(|error| match error {
            Error::File(source) => self.err(&shown, source),
            error => error,
        })?;
        let leaf = Path::new(key).file_name().ok_or(Error::Path)?.to_owned();
        self.write_temp(source, &shown)?;
        step(Step::Prepared, &shown)?;
        let hash = hash_temp(&self.game_dir).map_err(|e| self.err(&shown, e))?;
        let mut list = copy_list(old);
        if !list.contains(&hash) {
            list.push(hash);
        }
        self.set(key, &Put::Copy(list));
        self.save()?;
        step(Step::Marked, &shown)?;
        self.rename_temp(&parent, &leaf, &shown)?;
        step(Step::Written, &shown)?;
        self.set(key, &Put::Copy(vec![hash]));
        self.save()?;
        step(Step::Done, &shown)
    }

    fn put_link(&mut self, key: &str, target: &Path, old: Option<&Put>) -> Result<(), Error> {
        let shown = self.mods_path.join(key);
        let parent = files::parent(&self.mods_path, key).map_err(|error| match error {
            Error::File(source) => self.err(&shown, source),
            error => error,
        })?;
        let leaf = Path::new(key).file_name().ok_or(Error::Path)?.to_owned();
        unlink_temp(&self.game_dir).map_err(|e| self.err(&shown, e))?;
        symlinkat(target, &self.game_dir, WRITING).map_err(|e| self.err(&shown, e.into()))?;
        step(Step::Prepared, &shown)?;
        let mut list = link_list(old);
        if !list.iter().any(|known| known == target) {
            list.push(target.to_owned());
        }
        self.set(key, &Put::Link(list));
        self.save()?;
        step(Step::Marked, &shown)?;
        self.rename_temp(&parent, &leaf, &shown)?;
        step(Step::Written, &shown)?;
        self.set(key, &Put::Link(vec![target.to_owned()]));
        self.save()?;
        step(Step::Done, &shown)
    }

    fn write_temp(&mut self, source: &Path, shown: &Path) -> Result<(), Error> {
        unlink_temp(&self.game_dir).map_err(|e| self.err(shown, e))?;
        let fd = openat2(
            &self.game_dir,
            WRITING,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::from_bits_truncate(0o644),
            RESOLVE,
        )
        .map_err(|e| self.err(shown, e.into()))?;
        let mut out = File::from(fd);
        let mut input = files::open_own(source).map_err(|e| self.err(source, e))?;
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let count = match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(self.err(source, error)),
            };
            out.write_all(&buffer[..count])
                .map_err(|e| self.err(shown, e))?;
        }
        out.sync_all().map_err(|e| self.err(shown, e))?;
        Ok(())
    }

    fn rename_temp(&self, parent: &File, leaf: &OsStr, shown: &Path) -> Result<(), Error> {
        renameat(&self.game_dir, WRITING, parent, leaf).map_err(|e| self.err(shown, e.into()))?;
        parent.sync_all().map_err(|e| self.err(shown, e))?;
        self.game_dir.sync_all().map_err(|e| self.err(shown, e))?;
        Ok(())
    }

    fn move_aside(&mut self, dir: &File, name: &OsStr, shown: &Path) -> Result<(), Error> {
        let aside = self.aside_dir()?;
        let mut taken = HashSet::new();
        for entry in Dir::read_from(&aside).map_err(|e| self.err(shown, e.into()))? {
            let entry = entry.map_err(|e| self.err(shown, e.into()))?;
            taken.insert(OsString::from_vec(entry.file_name().to_bytes().to_vec()));
        }
        let mut dest = name.to_os_string();
        let mut number = 2_u32;
        while taken.contains(&dest) {
            let mut bytes = name.as_bytes().to_vec();
            bytes.extend_from_slice(format!(" ({number})").as_bytes());
            dest = OsString::from_vec(bytes);
            number += 1;
        }
        let aside_path = self.game_path.join(SET_ASIDE);
        renameat(dir, name, &aside, &dest).map_err(|e| self.err(&aside_path, e.into()))?;
        dir.sync_all().map_err(|e| self.err(shown, e))?;
        aside.sync_all().map_err(|e| self.err(&aside_path, e))?;
        step(Step::Written, shown)
    }

    fn aside_dir(&mut self) -> Result<File, Error> {
        if let Some(aside) = &self.aside {
            return aside.try_clone().map_err(Error::from);
        }
        let path = self.game_path.join(SET_ASIDE);
        match rustix::fs::mkdirat(&self.game_dir, SET_ASIDE, Mode::from_bits_truncate(0o755)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(self.err(&path, error.into())),
        }
        let aside = files::directory(&path).map_err(Error::from)?;
        self.aside = Some(aside.try_clone().map_err(Error::from)?);
        Ok(aside)
    }

    fn set(&mut self, key: &str, put: &Put) {
        let old = self.record.files.insert(key.to_owned(), put.clone());
        if old.as_ref() != Some(put) {
            self.dirty = true;
        }
    }

    fn drop_key(&mut self, key: &str) {
        if self.record.files.remove(key).is_some() {
            self.dirty = true;
        }
    }

    fn save(&mut self) -> Result<(), Error> {
        if !self.dirty {
            return Ok(());
        }
        let files = &self.record.files;
        self.record.whose.retain(|key, _| files.contains_key(key));
        self.tools.check()?;
        let store = self.tools.store();
        let dir = files::directory(&store).map_err(Error::from)?;
        if self.record.files.is_empty() {
            if self.has_record {
                unlinkat(&dir, RECORD, AtFlags::empty())
                    .map_err(|e| self.err(&self.record_path, e.into()))?;
                dir.sync_all().map_err(|e| self.err(&store, e))?;
                self.has_record = false;
            }
        } else {
            let bytes = serde_json::to_vec(&self.record)
                .map_err(io::Error::from)
                .map_err(|e| self.err(&self.record_path, e))?;
            let _ = unlinkat(&dir, RECORD_WRITING, AtFlags::empty());
            let fd = openat2(
                &dir,
                RECORD_WRITING,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
                Mode::from_bits_truncate(0o600),
                RESOLVE,
            )
            .map_err(|e| self.err(&self.record_path, e.into()))?;
            let mut temp = File::from(fd);
            temp.write_all(&bytes)
                .map_err(|e| self.err(&self.record_path, e))?;
            temp.sync_all()
                .map_err(|e| self.err(&self.record_path, e))?;
            renameat(&dir, RECORD_WRITING, &dir, RECORD)
                .map_err(|e| self.err(&self.record_path, e.into()))?;
            dir.sync_all().map_err(|e| self.err(&store, e))?;
            self.has_record = true;
        }
        self.dirty = false;
        Ok(())
    }
}

fn copy_list(put: Option<&Put>) -> Vec<Sha256> {
    match put {
        Some(Put::Copy(list)) => list.clone(),
        _ => Vec::new(),
    }
}

fn link_list(put: Option<&Put>) -> Vec<PathBuf> {
    match put {
        Some(Put::Link(list)) => list.clone(),
        _ => Vec::new(),
    }
}

fn hash_file(mut file: File) -> io::Result<Sha256> {
    let mut hash = Hasher::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let count = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hash.update(&buffer[..count]);
    }
    Ok(hash.finish())
}

fn hash_source(path: &Path) -> io::Result<Sha256> {
    hash_file(files::open_own(path)?)
}

fn hash_child(dir: &File, name: &OsStr) -> io::Result<Sha256> {
    hash_file(open_plain(dir, name)?)
}

fn hash_temp(game_dir: &File) -> io::Result<Sha256> {
    hash_file(open_plain(game_dir, OsStr::new(WRITING))?)
}
