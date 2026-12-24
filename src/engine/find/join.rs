//! Joining a game folder and an exe from anywhere in one folder of links.
//!
//! larp takes the folder of the exe it is given as the game folder, so both have
//! to lie in one folder. The originals are only read: the joined folder holds
//! one link for each entry of the game folder and one for the exe.
//!
//! The game can write in the joined folder and beside it. Nothing in there is
//! followed, and only a link is ever removed: one whose name and target both
//! stand in the record of the links made here, on Windows a second name whose
//! identity the record kept, or the empty folder of a junction cut short under a
//! name the record holds. That record lies beside the joined folder, under its
//! name with `.links` added, and is written before the links change, so a call
//! that was cut short is completed by the next one. The record is trusted for
//! the names it holds: a forged entry can make a join put the original in place
//! of the game's own file in the joined folder, or remove the file it names
//! there, which the game could do to itself anyway.
//!
//! The joined folder is looked at before it is changed, so call [`join`] while
//! no game runs in it.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use super::{
    CONFIG_FILE, FileKind, Refused, Stop, base_name, characters, fetched_kind, resolve, same_name,
    unreadable,
};

/// The largest record that is read, in bytes: over 100,000 links of usual length.
const RECORD_LIMIT: u64 = 64 * 1024 * 1024;
/// The joined folder's name below the data folder's `game` folder: Linux's `joined`, and on
/// Windows `joined-windows`, a name of its own so one data folder used by both keeps one joined
/// folder and one record for each.
#[cfg(target_os = "windows")]
const FOLDER: &str = "joined-windows";
#[cfg(not(target_os = "windows"))]
const FOLDER: &str = "joined";

/// Where a joined folder lies below `data_folder`.
#[must_use]
pub fn joined_folder(data_folder: &Path) -> PathBuf {
    data_folder.join("game").join(FOLDER)
}

/// What is joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Originals<'a> {
    /// The game folder.
    pub game_folder: &'a Path,
    /// The exe, from anywhere.
    pub exe: &'a Path,
    /// The exe's name as the game config gives it. Of a name that is a path,
    /// the last part counts.
    pub exe_name: &'a str,
}

/// A joined folder that is ready for larp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joined {
    /// The joined folder, as a full path without links.
    pub folder: PathBuf,
    /// The exe in it, which is the path larp gets.
    pub exe: PathBuf,
    /// What the links lead to, for the sandbox to show read-only at these very
    /// paths: the game folder, and the exe unless it lies in there. A link in the
    /// game folder that leads out of it is not followed: what it leads to was not
    /// picked.
    ///
    /// A file stands here as itself, never as the folder it lies in, because an
    /// exe may lie loose in the person's home.
    pub read_only: Vec<PathBuf>,
    /// Places in the joined folder where the game put something of its own
    /// instead of a link made here. They stay as the game left them.
    pub kept: Vec<PathBuf>,
}

/// Why nothing was joined.
///
/// Only after [`Self::Unusable`], [`Self::CrossDrive`] or [`Self::Symlink`]
/// may the joined folder have changed, and the next call goes on from there.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JoinError {
    /// The path larp would get holds a character its start cannot pass on.
    #[error("larp would get the path {}, and its start cannot pass on {}", .0.path.display(), .0.character)]
    Refused(Refused),
    /// The game folder, the exe or something in the game folder is not there or
    /// cannot be used.
    #[error(transparent)]
    Original(#[from] Stop),
    /// The game folder holds no game config, as the empty folder does that an
    /// unmounted drive leaves behind.
    #[error("{} holds no game config", .0.display())]
    NoConfig(PathBuf),
    /// The name for the exe is no file name.
    #[error("{0:?} is no name for an exe")]
    ExeName(String),
    /// The joined folder would hold an original, or lie in or beside one.
    #[error("the joined folder {} and {} have to lie apart", folder.display(), original.display())]
    Overlap {
        /// The joined folder.
        folder: PathBuf,
        /// The original.
        original: PathBuf,
    },
    /// Something that is no folder lies where the joined folder belongs.
    #[error("{} is not a folder", .0.display())]
    NotAFolder(PathBuf),
    /// Files, folders or links that were not made here lie where links belong.
    #[error("{} is in the way of a link to a game file", named(.0))]
    InTheWay(Vec<PathBuf>),
    /// The record beside the joined folder was not written here.
    #[error("the list of links {} is damaged", .0.display())]
    Record(PathBuf),
    /// A file on another drive than the joined folder, or anything on a network share, needs a
    /// symbolic link, which Windows lets only an administrator or Developer Mode make.
    #[error(
        "{} lies on another drive than {}, and Windows lets only an administrator or Developer Mode link it there",
        .original.display(),
        .folder.display()
    )]
    CrossDrive {
        /// The joined folder.
        folder: PathBuf,
        /// The file it has to link.
        original: PathBuf,
    },
    /// A link in the game folder, or a file Windows gives this user no second name of, needs a
    /// symbolic link, which Windows lets only an administrator or Developer Mode make.
    #[error("{} needs a symbolic link that only an administrator or Developer Mode may make", .0.display())]
    Symlink(PathBuf),
    /// Reading or changing something in or beside the joined folder failed.
    #[error("{} cannot be used: {kind}", path.display())]
    Unusable {
        /// What was read, made or removed.
        path: PathBuf,
        /// What that answered.
        kind: io::ErrorKind,
    },
}

/// Links an exe and every entry of a game folder into one folder.
///
/// `folder` is made when it is not there. It lies right in a folder that the
/// game cannot replace: a link on the way to it is followed, a link in its
/// place is refused.
///
/// Everything is looked at before anything changes. A link of an earlier call
/// that nothing wants any more is removed, and whatever else lies in the folder
/// stays.
///
/// # Errors
///
/// A [`JoinError`]. An original is never changed, whatever the answer.
pub fn join(originals: &Originals<'_>, folder: &Path) -> Result<Joined, JoinError> {
    join_with(originals, folder, link::make)
}

/// [`join`] with `make` making each link: this system's own, or a stand-in in a test.
fn join_with(
    originals: &Originals<'_>,
    folder: &Path,
    make: impl Fn(&Path, &Path) -> Result<(), link::Error>,
) -> Result<Joined, JoinError> {
    let folder = without_links(folder)?;
    let exe_name = OsStr::new(base_name(originals.exe_name));
    if !is_file_name(exe_name) {
        return Err(JoinError::ExeName(originals.exe_name.to_owned()));
    }
    let exe = folder.join(exe_name);
    characters(&exe).map_err(JoinError::Refused)?;

    let Wanted { links, read_only } = look_at(originals, exe_name, &folder)?;
    let record_path = beside(&folder, ".links");
    let recorded = read_record(&record_path)?;
    let plan = Plan::new(&folder, exe_name, &links, &recorded)?;

    fs::create_dir_all(&folder).map_err(|error| unusable(&folder, &error))?;
    let mut during = recorded.clone();
    for (name, targets) in &plan.record {
        during
            .entry(name.clone())
            .or_default()
            .extend(targets.iter().cloned());
    }
    if during != recorded {
        write_record(&folder, &record_path, &during)?;
    }
    for path in &plan.stale {
        link::remove(path).map_err(|error| unusable(path, &error))?;
    }
    for (path, original) in &plan.missing {
        make(original, path).map_err(|error| match error {
            #[cfg(windows)]
            link::Error::CrossDrive => JoinError::CrossDrive {
                folder: folder.clone(),
                original: original.to_path_buf(),
            },
            #[cfg(windows)]
            link::Error::Symlink => JoinError::Symlink(path.clone()),
            link::Error::Io(error) => unusable(path, &error),
        })?;
    }
    if plan.record != during {
        write_record(&folder, &record_path, &plan.record)?;
    }
    Ok(Joined {
        folder,
        exe,
        read_only,
        kept: plan.kept,
    })
}

/// Everything here that knows how this system links a file or folder.
mod link {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::{fs, io};

    use super::{Made, Place};

    /// Why a link was not made.
    pub(super) enum Error {
        /// Windows refused the symbolic link a file on another drive, or anything on a network
        /// share, needs: the process has no administrator's rights and the computer is not in
        /// Developer Mode.
        #[cfg(windows)]
        CrossDrive,
        /// Windows refused the symbolic link a link in the game folder, or a file without a second
        /// name, needs: the process has no administrator's rights and the computer is not in
        /// Developer Mode.
        #[cfg(windows)]
        Symlink,
        /// What the system answered.
        Io(io::Error),
    }

    impl From<io::Error> for Error {
        fn from(error: io::Error) -> Self {
            Self::Io(error)
        }
    }

    /// Makes a link, unless something lies in its place already.
    #[cfg(unix)]
    pub(super) fn make(original: &Path, link: &Path) -> Result<(), Error> {
        std::os::unix::fs::symlink(original, link)?;
        Ok(())
    }

    /// Makes a link that needs no privilege where Windows has one: a junction for a folder, a
    /// second name for a file. A symlink, which only an administrator or Developer Mode may make,
    /// stands for anything on a network share, because a junction links only this computer's own
    /// drives, for a file on another drive than the joined folder or one Windows gives no second
    /// name, and for a link to a file the game folder holds, whose target a second name would read
    /// from the joined folder.
    #[cfg(windows)]
    pub(super) fn make(original: &Path, link: &Path) -> Result<(), Error> {
        use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};

        let kind = fs::symlink_metadata(original)?.file_type();
        let is_folder = kind.is_dir() || kind.is_symlink_dir();
        let on_a_share = is_remote(original);
        if on_a_share && is_folder {
            symlink(original, link, Error::CrossDrive, |original, link| {
                symlink_dir(original, link)
            })
        } else if on_a_share {
            symlink(original, link, Error::CrossDrive, |original, link| {
                symlink_file(original, link)
            })
        } else if is_folder {
            junction::create(original, link)?;
            Ok(())
        } else if kind.is_symlink() {
            link_symlink(original, link, |original, link| {
                symlink_file(original, link)
            })
        } else {
            link_file(
                original,
                link,
                |original, link| fs::hard_link(original, link),
                |original, link| symlink_file(original, link),
            )
        }
    }

    /// Links a game folder's own link: a symbolic link, whatever its target's drive.
    #[cfg(windows)]
    pub(super) fn link_symlink(
        original: &Path,
        link: &Path,
        symlink_file: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<(), Error> {
        symlink(original, link, Error::Symlink, symlink_file)
    }

    /// Links a file: a second name, or a symbolic link when it lies on another drive or Windows
    /// refuses this user a second name of it.
    #[cfg(windows)]
    pub(super) fn link_file(
        original: &Path,
        link: &Path,
        hard_link: impl FnOnce(&Path, &Path) -> io::Result<()>,
        symlink_file: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<(), Error> {
        match hard_link(original, link) {
            Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                symlink(original, link, Error::CrossDrive, symlink_file)
            }
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                symlink(original, link, Error::Symlink, symlink_file)
            }
            made => {
                made?;
                Ok(())
            }
        }
    }

    /// The Win32 error `CreateSymbolicLink` answers when the process lacks the
    /// `SeCreateSymbolicLinkPrivilege` and the computer is not in Developer Mode.
    #[cfg(windows)]
    const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

    /// Makes a symbolic link. Windows refusing the privilege this process lacks is `refusal`;
    /// anything else is what the system said.
    #[cfg(windows)]
    pub(super) fn symlink(
        original: &Path,
        link: &Path,
        refusal: Error,
        make: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<(), Error> {
        make(original, link).map_err(|error| {
            if error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD) {
                refusal
            } else {
                Error::Io(error)
            }
        })
    }

    /// Whether a path lies on a network share.
    #[cfg(windows)]
    pub(super) fn is_remote(path: &Path) -> bool {
        use std::path::{Component, Prefix};

        matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
        )
    }

    /// Removes a link and leaves what it leads to.
    #[cfg(unix)]
    pub(super) fn remove(link: &Path) -> io::Result<()> {
        fs::remove_file(link)
    }

    /// A junction, a folder's symlink and the empty folder of a junction cut short go as folders:
    /// removing a folder never takes one that holds anything.
    #[cfg(windows)]
    pub(super) fn remove(link: &Path) -> io::Result<()> {
        use std::os::windows::fs::FileTypeExt;

        let kind = fs::symlink_metadata(link)?.file_type();
        if kind.is_dir() || kind.is_symlink_dir() {
            fs::remove_dir(link)
        } else {
            fs::remove_file(link)
        }
    }

    /// The target a link names, spelled as an original is.
    #[cfg(unix)]
    pub(super) fn target(named: PathBuf) -> PathBuf {
        named
    }

    /// A junction and a symlink to a full path name it with `\\?\` in front.
    #[cfg(windows)]
    pub(super) fn target(named: PathBuf) -> PathBuf {
        crate::engine::state::without_verbatim(named)
    }

    /// What lies at `path` when it is no symlink: on Unix never a link made here.
    #[cfg(unix)]
    #[expect(
        clippy::unnecessary_wraps,
        reason = "the Windows body reads the place, and the caller keeps this one shape"
    )]
    pub(super) fn other(
        _path: &Path,
        _metadata: &fs::Metadata,
        _wanted: Option<&Path>,
        _made: Option<&BTreeSet<Made>>,
    ) -> io::Result<Place> {
        Ok(Place::Other)
    }

    /// A file that is a second name of `wanted`, or of one the record names, is a link made here.
    /// A recorded identity that matches the file says that second name is stale: a wanted
    /// original was replaced since it was linked, or nothing wants that name any more. An empty
    /// folder is a junction cut short between making its folder and pointing it.
    ///
    /// An original counts only where it lies outside the joined folder once its links are
    /// followed: the record can name a file in there, and removing a second name then leaves the
    /// file under the first.
    #[cfg(windows)]
    pub(super) fn other(
        path: &Path,
        metadata: &fs::Metadata,
        wanted: Option<&Path>,
        made: Option<&BTreeSet<Made>>,
    ) -> io::Result<Place> {
        use super::super::identity;

        if metadata.is_dir() {
            let is_empty = fs::read_dir(path)?.next().is_none();
            let waits_for_folder = wanted.is_some_and(is_folder)
                || made.is_some_and(|made| made.iter().any(|made| is_folder(&made.target)));
            return Ok(if is_empty && waits_for_folder {
                Place::Unfinished
            } else {
                Place::Other
            });
        }
        let own = identity(path)?;
        let folder = path.parent().unwrap_or(path);
        if let Some(wanted) = wanted
            && outside(folder, wanted)
            && identity(wanted).is_ok_and(|identity| identity == own)
        {
            return Ok(Place::Link(wanted.to_path_buf()));
        }
        if let Some(made) = made
            && made.iter().any(|made| {
                made.second.is_some_and(|second| second == own) && outside(folder, &made.target)
            })
        {
            return Ok(Place::Stale);
        }
        Ok(Place::Other)
    }

    /// Whether `path` lies outside `folder`, also when its end is not there yet: existing links
    /// are followed and the rest is taken as written.
    #[cfg(windows)]
    fn outside(folder: &Path, path: &Path) -> bool {
        use super::super::resolve;
        use super::starts_with_path;

        if let Ok(real) = resolve(path) {
            return !starts_with_path(&real, folder);
        }
        let Ok(full) = std::path::absolute(path) else {
            return false;
        };
        let mut real = full.clone();
        for step in full.ancestors().skip(1) {
            match fs::canonicalize(step) {
                Ok(step_real) => {
                    let step_real = crate::engine::state::without_verbatim(step_real);
                    real = full
                        .strip_prefix(step)
                        .map_or(real, |rest| step_real.join(rest));
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return false,
            }
        }
        !starts_with_path(&real, folder)
    }

    /// Whether `path` is a folder or a link to one, as far as it is there.
    #[cfg(windows)]
    fn is_folder(path: &Path) -> bool {
        fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
    }
}

/// What the joined folder has to hold.
struct Wanted {
    /// Each link's name and the original it leads to.
    links: BTreeMap<OsString, PathBuf>,
    read_only: Vec<PathBuf>,
}

/// Looks at every original. A link in the game folder is followed here when it
/// stays in the game folder, so that no link in the joined folder needs more
/// than the game folder to be shown.
fn look_at(
    originals: &Originals<'_>,
    exe_name: &OsStr,
    folder: &Path,
) -> Result<Wanted, JoinError> {
    let game_folder = original(originals.game_folder, FileKind::Folder, Stop::NotAFolder)?;
    let exe = original(originals.exe, FileKind::Program, Stop::NotAProgram)?;

    let cannot_read = |error: io::Error| unreadable(&game_folder, &error);
    let mut read_only = vec![game_folder.clone(), exe.clone()];
    let mut reached = read_only.clone();
    let mut links = BTreeMap::new();
    let mut has_config = false;
    for entry in fs::read_dir(&game_folder).map_err(cannot_read)? {
        let entry = entry.map_err(cannot_read)?;
        let name = entry.file_name();
        has_config |= same_name(&name, OsStr::new(CONFIG_FILE));
        // Windows programs ignore upper and lower case: a second file of this
        // name could be started in place of the picked one.
        if same_name(&name, exe_name) {
            continue;
        }
        let mut target = entry.path();
        if entry.file_type().map_err(cannot_read)?.is_symlink() {
            let real = resolve(&target)?;
            if starts_with_path(&real, &game_folder) {
                target = real;
            } else {
                reached.push(real);
            }
        }
        links.insert(name, target);
    }
    if !has_config {
        return Err(JoinError::NoConfig(game_folder));
    }

    let lies_beside = exe
        .parent()
        .zip(folder.parent())
        .is_some_and(|(exe_parent, folder_parent)| same_path(exe_parent, folder_parent));
    if let Some(original) = reached
        .iter()
        .find(|original| starts_with_path(folder, original) || starts_with_path(original, folder))
        .or_else(|| lies_beside.then_some(&exe))
    {
        return Err(JoinError::Overlap {
            folder: folder.to_path_buf(),
            original: original.clone(),
        });
    }
    links.insert(exe_name.to_owned(), exe);
    // In this order a folder comes right before everything in it.
    read_only.sort_unstable();
    read_only.dedup_by(|next, kept| next.starts_with(kept));
    Ok(Wanted { links, read_only })
}

/// Whether `path` lies in `folder` or under it, comparing each name as the drive does: letter
/// case matters only on Linux.
fn starts_with_path(path: &Path, folder: &Path) -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let mut parts = path.components();
        folder.components().all(|step| {
            parts
                .next()
                .is_some_and(|part| same_name(part.as_os_str(), step.as_os_str()))
        })
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    path.starts_with(folder)
}

/// Whether two paths name the same place, comparing each name as the drive does.
fn same_path(left: &Path, right: &Path) -> bool {
    starts_with_path(left, right) && starts_with_path(right, left)
}

/// An original's path without links, when it is of the kind it has to be.
fn original(
    path: &Path,
    kind: FileKind,
    otherwise: impl FnOnce(PathBuf) -> Stop,
) -> Result<PathBuf, Stop> {
    let real = resolve(path)?;
    if fetched_kind(&real).map_err(|error| unreadable(path, &error))? == kind {
        Ok(real)
    } else {
        Err(otherwise(path.to_path_buf()))
    }
}

/// The volume serial number and file index Windows gives a file.
#[cfg(windows)]
type Identity = (u64, u64);

/// What a link the record names leads to, and on Windows the identity a second name made for it
/// had when it was made, so that replacing the original leaves a second name the record knows.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Made {
    target: PathBuf,
    #[cfg(windows)]
    second: Option<Identity>,
}

/// The record entry for a link this call wants to `original`.
#[cfg(unix)]
fn made_now(original: &Path) -> Made {
    Made {
        target: original.to_path_buf(),
    }
}

/// On Windows a regular file is linked under a second name, whose identity is kept with the
/// target; a folder is a junction and a link a symlink, which the target alone names.
#[cfg(windows)]
fn made_now(original: &Path) -> Made {
    let second = fs::symlink_metadata(original)
        .ok()
        .filter(fs::Metadata::is_file)
        .and_then(|_| super::identity(original).ok());
    Made {
        target: original.to_path_buf(),
        second,
    }
}

/// The names links were made under, each with the targets they were given. A
/// name has two targets while one link takes the place of another.
type Record = BTreeMap<OsString, BTreeSet<Made>>;

/// What has to change in the joined folder.
struct Plan<'a> {
    /// Links made here that have to go.
    stale: Vec<PathBuf>,
    /// Links that have to be made, with their originals.
    missing: Vec<(PathBuf, &'a Path)>,
    kept: Vec<PathBuf>,
    /// The record once that is done.
    record: Record,
}

impl<'a> Plan<'a> {
    fn new(
        folder: &Path,
        exe_name: &OsStr,
        links: &'a BTreeMap<OsString, PathBuf>,
        recorded: &Record,
    ) -> Result<Self, JoinError> {
        let mut plan = Self {
            stale: Vec::new(),
            missing: Vec::new(),
            kept: Vec::new(),
            record: Record::new(),
        };
        let mut in_the_way = Vec::new();
        for (name, original) in links {
            let path = folder.join(name);
            let targets = recorded.get(name);
            match Place::look_at(&path, Some(original.as_path()), targets)? {
                Place::Vacant => plan.missing.push((path, original)),
                Place::Link(target) if target == *original => {}
                Place::Link(target)
                    if targets
                        .is_some_and(|made| made.iter().any(|made| made.target == target)) =>
                {
                    plan.stale.push(path.clone());
                    plan.missing.push((path, original));
                }
                #[cfg(windows)]
                Place::Stale => {
                    plan.stale.push(path.clone());
                    plan.missing.push((path, original));
                }
                #[cfg(windows)]
                Place::Unfinished if targets.is_some() => {
                    plan.stale.push(path.clone());
                    plan.missing.push((path, original));
                }
                // The game may replace a file of its folder with a version of
                // its own, but never the exe that is started.
                Place::Link(_) | Place::Other if targets.is_some() && name != exe_name => {
                    plan.kept.push(path);
                }
                Place::Link(_) | Place::Other => in_the_way.push(path),
                #[cfg(windows)]
                Place::Unfinished => in_the_way.push(path),
            }
            plan.record
                .insert(name.clone(), BTreeSet::from([made_now(original)]));
        }
        if !in_the_way.is_empty() {
            return Err(JoinError::InTheWay(in_the_way));
        }
        for (name, targets) in recorded {
            if links.contains_key(name) {
                continue;
            }
            let path = folder.join(name);
            match Place::look_at(&path, None, Some(targets))? {
                Place::Vacant => {}
                Place::Link(target) if targets.iter().any(|made| made.target == target) => {
                    plan.stale.push(path);
                }
                #[cfg(windows)]
                Place::Stale => plan.stale.push(path),
                #[cfg(windows)]
                Place::Unfinished => plan.stale.push(path),
                // The game's own version stays known as one, for when its
                // original is wanted again.
                Place::Link(_) | Place::Other => {
                    plan.record.insert(name.clone(), targets.clone());
                }
            }
        }
        Ok(plan)
    }
}

/// What lies where a link belongs.
enum Place {
    Vacant,
    /// A link, and the target it names.
    Link(PathBuf),
    /// The empty folder a junction leaves when it is cut short before it points anywhere.
    #[cfg(windows)]
    Unfinished,
    /// On Windows a second name the record names by the identity it had when made, for a wanted
    /// original replaced since or a name nothing wants any more.
    #[cfg(windows)]
    Stale,
    Other,
}

impl Place {
    /// Looks at the place of a link to the wanted original, or to one the record names.
    fn look_at(
        path: &Path,
        wanted: Option<&Path>,
        made: Option<&BTreeSet<Made>>,
    ) -> Result<Self, JoinError> {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_symlink() => {
                fs::read_link(path).map(|target| Self::Link(link::target(target)))
            }
            Ok(metadata) => link::other(path, &metadata, wanted, made),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::Vacant),
            Err(error) => Err(error),
        }
        .map_err(|error| unusable(path, &error))
    }
}

/// The joined folder's path without links, spelled as the folder on disk is when its end is there,
/// also when its end is not there yet.
fn without_links(folder: &Path) -> Result<PathBuf, JoinError> {
    let cannot_use = |error: io::Error| unusable(folder, &error);
    let full = std::path::absolute(folder).map_err(cannot_use)?;
    let (Some(parent), Some(_)) = (full.parent(), full.file_name()) else {
        return Err(JoinError::NotAFolder(folder.to_path_buf()));
    };
    let mut real = full.clone();
    for step in parent.ancestors() {
        match fs::canonicalize(step) {
            Ok(step_real) => {
                #[cfg(windows)]
                let step_real = crate::engine::state::without_verbatim(step_real);
                real = full
                    .strip_prefix(step)
                    .map_or(real, |rest| step_real.join(rest));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(cannot_use(error)),
        }
    }
    match fs::symlink_metadata(&real) {
        Ok(metadata) if metadata.is_dir() => {
            let real = fs::canonicalize(&real).map_err(cannot_use)?;
            #[cfg(windows)]
            let real = crate::engine::state::without_verbatim(real);
            Ok(real)
        }
        Ok(_) => Err(JoinError::NotAFolder(real)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(real),
        Err(error) => Err(cannot_use(error)),
    }
}

/// The path beside a folder that has its name and an ending.
fn beside(folder: &Path, ending: &str) -> PathBuf {
    let mut path = folder.as_os_str().to_owned();
    path.push(ending);
    path.into()
}

/// Reads the record. The game can write there too, so it is judged like any
/// other input: what it names can only ever make this module remove a link, or
/// on Windows a second name in the joined folder whose identity it kept.
fn read_record(path: &Path) -> Result<Record, JoinError> {
    let cannot_use = |error: io::Error| unusable(path, &error);
    match fs::symlink_metadata(path) {
        // Opening a pipe would wait for its other end.
        Ok(metadata) if !metadata.is_file() => return Err(JoinError::Record(path.to_path_buf())),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Record::new()),
        Err(error) => return Err(cannot_use(error)),
    }
    let mut bytes = Vec::new();
    let length = File::open(path)
        .and_then(|file| file.take(RECORD_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(cannot_use)?;
    if length as u64 > RECORD_LIMIT {
        return Err(JoinError::Record(path.to_path_buf()));
    }
    parse_record(&bytes).ok_or_else(|| JoinError::Record(path.to_path_buf()))
}

/// A record is each link's name and target in turn, and on Windows also the identity of the
/// second name that target was linked under, if any. A name is kept as this system's own bytes,
/// so no name is lost: on Unix the path's own bytes, each field ended by the one byte no Unix
/// path can hold; on Windows the UTF-16 code units, each field with its length in front, because
/// those bytes hold zeros of their own.
#[cfg(unix)]
fn parse_record(bytes: &[u8]) -> Option<Record> {
    let mut record = Record::new();
    if bytes.is_empty() {
        return Some(record);
    }
    let mut fields = bytes
        .strip_suffix(b"\0")?
        .split(|&byte| byte == 0)
        .map(OsStr::from_bytes);
    while let Some(name) = fields.next() {
        let target = fields.next()?;
        if !is_file_name(name) {
            return None;
        }
        record.entry(name.to_owned()).or_default().insert(Made {
            target: target.into(),
        });
    }
    Some(record)
}

#[cfg(windows)]
fn parse_record(bytes: &[u8]) -> Option<Record> {
    let mut record = Record::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (name, target, second, left) = codec::next_link(rest)?;
        rest = left;
        if !is_file_name(&name) {
            return None;
        }
        record.entry(name).or_default().insert(Made {
            target: target.into(),
            second,
        });
    }
    Some(record)
}

#[cfg(unix)]
mod codec {
    use super::{Made, OsStr};

    pub(super) fn push_link(out: &mut Vec<u8>, name: &OsStr, made: &Made) {
        use std::os::unix::ffi::OsStrExt as _;
        for field in [name, made.target.as_os_str()] {
            out.extend_from_slice(field.as_bytes());
            out.push(0);
        }
    }
}

#[cfg(windows)]
mod codec {
    use super::{Identity, Made, OsStr};
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};

    /// Writes a name, its target and the identity of a second name made for it, if one was.
    pub(super) fn push_link(out: &mut Vec<u8>, name: &OsStr, made: &Made) {
        push_field(out, name);
        push_field(out, made.target.as_os_str());
        match made.second {
            Some((volume, index)) => {
                let mut identity = [0_u8; 16];
                identity[..8].copy_from_slice(&volume.to_le_bytes());
                identity[8..].copy_from_slice(&index.to_le_bytes());
                push_bytes(out, &identity);
            }
            None => push_bytes(out, &[]),
        }
    }

    fn push_field(out: &mut Vec<u8>, name: &OsStr) {
        let bytes: Vec<u8> = name.encode_wide().flat_map(u16::to_le_bytes).collect();
        push_bytes(out, &bytes);
    }

    fn push_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
        out.extend_from_slice(
            &u32::try_from(bytes.len())
                .expect("a field is far below 4 GiB")
                .to_le_bytes(),
        );
        out.extend_from_slice(bytes);
    }

    /// The next name, target and identity of a second name at the start of `bytes`, and what
    /// follows them.
    pub(super) fn next_link(bytes: &[u8]) -> Option<(OsString, OsString, Option<Identity>, &[u8])> {
        let (name, left) = take_field(bytes)?;
        let (target, left) = take_field(left)?;
        let (field, left) = take_raw(left)?;
        let second = match field.len() {
            0 => None,
            16 => {
                let volume = u64::from_le_bytes(field[..8].try_into().ok()?);
                let index = u64::from_le_bytes(field[8..].try_into().ok()?);
                Some((volume, index))
            }
            _ => return None,
        };
        Some((name, target, second, left))
    }

    fn take_field(bytes: &[u8]) -> Option<(OsString, &[u8])> {
        let (field, left) = take_raw(bytes)?;
        if !field.len().is_multiple_of(2) {
            return None;
        }
        let wide: Vec<u16> = field
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        Some((OsString::from_wide(&wide), left))
    }

    fn take_raw(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
        let length = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
        let field = bytes.get(4..4 + length)?;
        Some((field, &bytes[4 + length..]))
    }
}

/// Replaces the record in one step, so that it is always a whole one.
fn write_record(folder: &Path, path: &Path, record: &Record) -> Result<(), JoinError> {
    let mut bytes = Vec::new();
    for (name, targets) in record {
        for made in targets {
            codec::push_link(&mut bytes, name.as_os_str(), made);
        }
    }
    let new = beside(folder, ".links.new");
    let write = || {
        match fs::remove_file(&new) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        // Never the file a link in this place leads to.
        let mut file = File::create_new(&new)?;
        file.write_all(&bytes)?;
        file.sync_all()
    };
    write().map_err(|error| unusable(&new, &error))?;
    fs::rename(&new, path).map_err(|error| unusable(path, &error))
}

/// Whether a name is one file's name, and no path.
fn is_file_name(name: &OsStr) -> bool {
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(part)), None) if part == name)
}

fn unusable(path: &Path, error: &io::Error) -> JoinError {
    JoinError::Unusable {
        path: path.to_path_buf(),
        kind: error.kind(),
    }
}

/// The first path and how many more there are.
fn named(paths: &[PathBuf]) -> String {
    match paths {
        [] => String::new(),
        [path] => path.display().to_string(),
        [path, more @ ..] => format!("{} (and {} more)", path.display(), more.len()),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    use super::{CONFIG_FILE, JoinError, Originals, join, join_with, link};

    /// A folder of its own holding a game folder with a config and one file, an exe, and a
    /// joined folder to make in it.
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let root = tempfile::tempdir().expect("a temporary folder");
        let base = crate::engine::state::without_verbatim(
            fs::canonicalize(root.path()).expect("resolve the temporary folder"),
        );
        let game = base.join("games").join("one");
        let exe = base.join("downloads").join("game.exe");
        fs::create_dir_all(&game).expect("create the game folder");
        fs::create_dir_all(base.join("downloads")).expect("create the downloads folder");
        fs::write(game.join(CONFIG_FILE), b"<Game/>").expect("write the config");
        fs::write(game.join("pack.bin"), b"the pack").expect("write the pack");
        fs::write(&exe, b"MZ").expect("write the exe");
        let joined = base.join("data").join("game").join("joined");
        (root, game, exe, joined)
    }

    #[test]
    fn a_cross_drive_link_without_the_privilege_is_its_own_problem() {
        let (_root, game, exe, joined) = fixture();
        let originals = Originals {
            game_folder: &game,
            exe: &exe,
            exe_name: "game.exe",
        };
        let refused = join_with(&originals, &joined, |original, link_path| {
            if link_path.ends_with("game.exe") {
                // ERROR_NOT_SAME_DEVICE, then ERROR_PRIVILEGE_NOT_HELD: no Developer Mode and no
                // administrator's rights.
                link::link_file(
                    original,
                    link_path,
                    |_, _| Err(io::Error::from_raw_os_error(17)),
                    |_, _| Err(io::Error::from_raw_os_error(1314)),
                )
            } else {
                link::make(original, link_path)
            }
        });
        let Err(JoinError::CrossDrive { folder, original }) = refused else {
            panic!("expected the cross-drive problem, got {refused:?}");
        };
        assert_eq!(folder, joined);
        assert_eq!(original, exe);
        assert_eq!(
            super::super::identity(&joined.join(CONFIG_FILE)).expect("the config link's identity"),
            super::super::identity(&game.join(CONFIG_FILE)).expect("the config's identity")
        );
        assert!(!joined.join("game.exe").exists());
        assert!(!joined.join("pack.bin").exists());

        // ERROR_ACCESS_DENIED is no claim of another drive.
        assert!(matches!(
            link::link_file(
                &exe,
                &joined.join("game.exe"),
                |_, _| Err(io::Error::from_raw_os_error(17)),
                |_, _| Err(io::Error::from_raw_os_error(5)),
            ),
            Err(link::Error::Io(error)) if error.raw_os_error() == Some(5)
        ));

        // The next call goes on from there.
        let answer = join(&originals, &joined).expect("a joined folder");
        assert_eq!(fs::read(answer.exe).expect("read the joined exe"), b"MZ");
        assert_eq!(
            fs::read(answer.folder.join("pack.bin")).expect("read the joined pack"),
            b"the pack"
        );
    }

    #[test]
    fn a_link_in_the_game_folder_without_the_privilege_is_its_own_problem() {
        let (_root, game, exe, joined) = fixture();
        let originals = Originals {
            game_folder: &game,
            exe: &exe,
            exe_name: "game.exe",
        };
        assert!(matches!(
            link::link_symlink(&exe, &joined.join("game.exe"), |_, _| {
                Err(io::Error::from_raw_os_error(1314))
            }),
            Err(link::Error::Symlink)
        ));
        assert!(matches!(
            link::link_symlink(&exe, &joined.join("game.exe"), |_, _| {
                Err(io::Error::from_raw_os_error(5))
            }),
            Err(link::Error::Io(error)) if error.raw_os_error() == Some(5)
        ));
        let refused = join_with(&originals, &joined, |original, link_path| {
            link::link_symlink(original, link_path, |_, _| {
                Err(io::Error::from_raw_os_error(1314))
            })
        });
        assert_eq!(refused, Err(JoinError::Symlink(joined.join(CONFIG_FILE))));

        let (_root, game, exe, joined) = fixture();
        let originals = Originals {
            game_folder: &game,
            exe: &exe,
            exe_name: "game.exe",
        };
        let refused = join_with(&originals, &joined, |_, _| {
            Err(link::Error::Io(io::Error::from_raw_os_error(5)))
        });
        assert_eq!(
            refused,
            Err(JoinError::Unusable {
                path: joined.join(CONFIG_FILE),
                kind: io::ErrorKind::PermissionDenied,
            })
        );
    }

    #[test]
    fn a_file_windows_gives_no_second_name_is_linked_by_a_symlink() {
        let (_root, _game, exe, joined) = fixture();
        let link_path = joined.join("game.exe");
        // ERROR_ACCESS_DENIED for the second name, then ERROR_PRIVILEGE_NOT_HELD.
        assert!(matches!(
            link::link_file(
                &exe,
                &link_path,
                |_, _| Err(io::Error::from_raw_os_error(5)),
                |_, _| Err(io::Error::from_raw_os_error(1314)),
            ),
            Err(link::Error::Symlink)
        ));
        // With the right, the symlink stands in for the second name.
        assert!(matches!(
            link::link_file(
                &exe,
                &link_path,
                |_, _| Err(io::Error::from_raw_os_error(5)),
                |_, _| Ok(()),
            ),
            Ok(())
        ));
        // A joined folder this user may not write in refuses both.
        assert!(matches!(
            link::link_file(
                &exe,
                &link_path,
                |_, _| Err(io::Error::from_raw_os_error(5)),
                |_, _| Err(io::Error::from_raw_os_error(5)),
            ),
            Err(link::Error::Io(error)) if error.raw_os_error() == Some(5)
        ));
    }

    #[test]
    fn a_network_share_is_known_by_its_path() {
        for (path, is_remote) in [
            (r"\\nas\games\one", true),
            (r"\\?\UNC\nas\games\one", true),
            (r"D:\games\one", false),
            (r"\\?\D:\games\one", false),
            (
                r"\\?\Volume{0b1c2d3e-0000-0000-0000-000000000000}\games",
                false,
            ),
        ] {
            assert_eq!(link::is_remote(Path::new(path)), is_remote, "{path}");
        }
    }
}
