//! Decides which folders of the host the game gets.

use std::fs;
use std::io;
use std::iter;
use std::ops::Range;
use std::os::unix::fs::FileTypeExt;
use std::path::{Component, Path, PathBuf};
use std::slice;

use super::{Error, ExtraFolder, Sandbox};
use crate::engine::find::colon;

/// Neither these nor anything in them may be given to the game: the kernel's and the system's own
/// files, and the sockets of the person's session.
const CLOSED: [&str; 7] = [
    "/dev",
    "/etc",
    "/proc",
    "/run",
    "/sys",
    "/tmp/.ICE-unix",
    "/tmp/.X11-unix",
];

/// Where desktops mount a person's drives, although it lies in `/run`.
const DRIVES: &str = "/run/media";

/// May not be given whole; a folder in them may.
const NOT_WHOLE: [&str; 2] = ["/usr", "/var"];

/// One file or folder that the game gets.
#[derive(Debug)]
pub(super) struct Mount {
    /// As the description spells it.
    pub(super) given: PathBuf,
    /// The same place without links.
    pub(super) real: PathBuf,
    pub(super) writable: bool,
}

impl Mount {
    fn new(path: &Path, writable: bool) -> Result<Self, Error> {
        refuse_unclear(path)?;
        let given = path.to_path_buf();
        match fs::canonicalize(path) {
            Ok(real) => Ok(Self {
                given,
                real,
                writable,
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(Error::Missing(given)),
            Err(source) => Err(Error::Unreadable {
                path: given,
                source,
            }),
        }
    }

    /// Whether the way to this mount leads through `folder`. When the game may write there, it can
    /// put a link in the way, and the next start would follow that link to anywhere.
    fn leads_through(&self, folder: &Path) -> bool {
        self.given
            .ancestors()
            .filter_map(|step| fs::canonicalize(step).ok())
            .any(|step| step.starts_with(folder))
    }
}

/// The session's socket without links.
pub(super) fn wayland_socket(wayland: &Path) -> Result<PathBuf, Error> {
    refuse_unclear(wayland)?;
    let is_socket =
        |path: &PathBuf| fs::metadata(path).is_ok_and(|found| found.file_type().is_socket());
    fs::canonicalize(wayland)
        .ok()
        .filter(is_socket)
        .ok_or_else(|| Error::NoWaylandSocket(wayland.to_path_buf()))
}

/// Every mount of the description, a folder before what lies in it. `wayland` is the socket
/// without links.
pub(super) fn resolve(sandbox: &Sandbox, wayland: Option<&Path>) -> Result<Vec<Mount>, Error> {
    refuse_unclear(&sandbox.program)?;
    let mut mounts = vec![mount(&sandbox.game, true)?];
    for path in &sandbox.read_only {
        mounts.push(mount(path, false)?);
    }
    let fixed = 1..mounts.len();
    for folder in &sandbox.extra {
        mounts.push(mount(&folder.path, folder.writable)?);
    }

    refuse_protected(sandbox, wayland, &mounts)?;
    if let Some(path) = &sandbox.saves.private {
        let active = mount(path, true)?;
        let store = sandbox.game.with_file_name("save-store");
        let shared = sandbox.game.join("data");
        let safe = crate::engine::saves::private_mount(&store, path);
        let same = fs::canonicalize(&shared).ok().as_ref() == Some(&shared);
        if !safe || active.real != *path || !same {
            return Err(Error::Protected {
                folder: path.clone(),
                protected: store,
            });
        }
        refuse_system(sandbox, wayland, slice::from_ref(&active))?;
        mounts.push(active);
    }
    if let Some(((_, folder), (_, other))) = overlaps(&mounts, &fixed).next() {
        return Err(Error::Overlap {
            folder: folder.given.clone(),
            other: other.given.clone(),
        });
    }
    mounts.sort_by_key(|mount| mount.real.components().count());
    Ok(mounts)
}

/// What [`Sandbox::start`] would answer for each of the extra folders of `sandbox`, in their order:
/// `Ok` for one it takes. Starts nothing; the folders the launcher makes for the game may not be
/// there yet, and are judged where they will lie.
pub fn check_extra(sandbox: &Sandbox) -> Vec<Result<(), Error>> {
    let wayland = sandbox.wayland.as_deref().map(without_links);
    let mut mounts: Vec<Mount> = iter::once((&sandbox.game, true))
        .chain(sandbox.read_only.iter().map(|path| (path, false)))
        .map(|(path, writable)| Mount {
            given: path.clone(),
            real: without_links(path),
            writable,
        })
        .collect();
    let fixed = 1..mounts.len();
    // Each folder's place among the mounts, once it passed the checks of its own.
    let placed: Vec<Result<usize, Error>> = sandbox
        .extra
        .iter()
        .map(|folder| {
            let mount = mount(&folder.path, folder.writable)?;
            refuse_protected(sandbox, wayland.as_deref(), slice::from_ref(&mount))?;
            mounts.push(mount);
            Ok(mounts.len().saturating_sub(1))
        })
        .collect();
    let overlapping: Vec<_> = overlaps(&mounts, &fixed).collect();
    placed
        .into_iter()
        .map(|placed| {
            let at = placed?;
            match overlapping
                .iter()
                .find(|((folder, _), (other, _))| *folder == at || *other == at)
            {
                Some(((_, folder), (_, other))) => Err(Error::Overlap {
                    folder: folder.given.clone(),
                    other: other.given.clone(),
                }),
                None => Ok(()),
            }
        })
        .collect()
}

/// Each writable mount, in their order, with the first other one that overlaps it, both with their
/// place in `mounts`; `fixed` are the places of the read-only folders of the launcher's own.
fn overlaps<'a>(
    mounts: &'a [Mount],
    fixed: &'a Range<usize>,
) -> impl Iterator<Item = ((usize, &'a Mount), (usize, &'a Mount))> + 'a {
    mounts
        .iter()
        .enumerate()
        .filter(|(_, mount)| mount.writable)
        .filter_map(move |(index, writable)| {
            let overlaps = |&(other_index, other): &(usize, &Mount)| {
                other_index != index
                    && (other.leads_through(&writable.real)
                        || fixed.contains(&other_index) && writable.real.starts_with(&other.real))
            };
            let other = mounts.iter().enumerate().find(overlaps)?;
            Some(((index, writable), other))
        })
}

fn refuse_protected(
    sandbox: &Sandbox,
    wayland: Option<&Path>,
    mounts: &[Mount],
) -> Result<(), Error> {
    refuse_system(sandbox, wayland, mounts)?;
    let store = sandbox.game.with_file_name("save-store");
    let claim = sandbox.game.with_file_name("instance.lock");
    let occupied = store.try_exists().unwrap_or(true) || claim.try_exists().unwrap_or(true);
    let other = sandbox.saves.other_data_folders.iter().flat_map(|data| {
        [data.join("save-store"), data.join("game/data")].map(|path| (path, true))
    });
    for (protected, protect_parent) in iter::once((store, occupied)).chain(other) {
        refuse_unclear(&protected)?;
        let real = without_links(&protected);
        for mount in mounts {
            if mount.real.starts_with(&real)
                || protect_parent && real.starts_with(&mount.real)
                || mount.given.starts_with(&protected)
                || mount.leads_through(&real)
            {
                return Err(Error::Protected {
                    folder: mount.given.clone(),
                    protected,
                });
            }
        }
    }
    Ok(())
}

fn refuse_system(sandbox: &Sandbox, wayland: Option<&Path>, mounts: &[Mount]) -> Result<(), Error> {
    // The person's own come first: they say more about a folder that shows several of these.
    let not_whole = [sandbox.person_home.as_path()]
        .into_iter()
        .chain(wayland.and_then(Path::parent))
        .chain(NOT_WHOLE.map(Path::new))
        .map(|path| (path, false));
    let closed = [sandbox.config.as_path()]
        .into_iter()
        .chain(CLOSED.map(Path::new))
        .map(|path| (path, true));
    for (protected, closed) in not_whole.chain(closed) {
        // A relative path protects nothing: it would match no folder.
        refuse_unclear(protected)?;
        let real = without_links(protected);
        let shows =
            |mount: &&Mount| real.starts_with(&mount.real) || closed && lies_in(&mount.real, &real);
        if let Some(mount) = mounts.iter().find(shows) {
            return Err(Error::Protected {
                folder: mount.given.clone(),
                protected: protected.to_path_buf(),
            });
        }
    }
    Ok(())
}

fn refuse_unclear(path: &Path) -> Result<(), Error> {
    if path.is_absolute() && !path.components().any(|part| part == Component::ParentDir) {
        Ok(())
    } else {
        Err(Error::NotAFullPath(path.to_path_buf()))
    }
}

/// A mount of `path`, refused when the path or the target of a link at it holds a colon:
/// Proton's container takes its folders as one list split at `:`. The path named is the one that
/// holds the colon.
fn mount(path: &Path, writable: bool) -> Result<Mount, Error> {
    colon(path).map_err(|refused| Error::Colon(refused.path))?;
    let mount = Mount::new(path, writable)?;
    colon(&mount.real).map_err(|refused| Error::Colon(refused.path))?;
    Ok(mount)
}

/// What the start refuses of each extra folder for its path alone, in their order: a path or the
/// target a link at it leads to holds a colon, which Proton's container cannot be given with the
/// sandbox on or off, as it takes its folders as one list split at `:`.
pub fn check_extra_colons(extra: &[ExtraFolder]) -> Vec<Result<(), Error>> {
    extra
        .iter()
        .map(|folder| colon(&folder.path).map_err(|refused| Error::Colon(refused.path)))
        .collect()
}

/// Whether `path` lies in the closed folder; a person's drive does not count as a part of `/run`.
fn lies_in(path: &Path, closed: &Path) -> bool {
    let on_a_drive = path.starts_with(DRIVES) && path != Path::new(DRIVES);
    path.starts_with(closed) && !(on_a_drive && Path::new(DRIVES).starts_with(closed))
}

/// Like [`fs::canonicalize`], for a path whose end may not exist yet.
fn without_links(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|start| {
            let rest = path.strip_prefix(start).ok()?;
            Some(fs::canonicalize(start).ok()?.join(rest))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_with_a_colon_is_refused_where_it_is_picked() {
        let made = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(made.path()).unwrap();
        let mut sandbox = layout(&root, true);
        let colon = root.join("disk/shots 12:30");
        fs::create_dir_all(&colon).unwrap();
        sandbox.extra = vec![folder(colon.clone(), true)];

        let before = check_extra(&sandbox);
        assert!(
            matches!(before.as_slice(), [Err(Error::Colon(path))] if *path == colon),
            "{before:?}"
        );
        assert!(
            matches!(&check_extra_colons(&sandbox.extra).as_slice(), [Err(Error::Colon(path))] if *path == colon)
        );
        assert!(matches!(
            resolve(&sandbox, None),
            Err(Error::Colon(path)) if path == colon
        ));

        // A link whose target lies in such a folder is refused as well, with the target's path.
        let link = root.join("disk/colon-link");
        std::os::unix::fs::symlink(&colon, &link).unwrap();
        sandbox.extra = vec![folder(link, true)];
        let before = check_extra(&sandbox);
        assert!(
            matches!(before.as_slice(), [Err(Error::Colon(path))] if *path == colon),
            "{before:?}"
        );
        assert!(
            matches!(&check_extra_colons(&sandbox.extra).as_slice(), [Err(Error::Colon(path))] if *path == colon)
        );
        assert!(matches!(
            resolve(&sandbox, None),
            Err(Error::Colon(path)) if path == colon
        ));
    }

    #[test]
    fn only_a_folder_on_a_drive_escapes_the_closed_run_folder() {
        let verdicts = [
            ("/run/user/1000", "/run"),
            ("/run/media", "/run"),
            ("/run/mediator/disk", "/run"),
            ("/run/media/person/disk/title", "/run"),
            ("/run/media/person/config/state", "/run/media/person/config"),
            ("/mnt/title", "/run"),
        ]
        .map(|(path, closed)| lies_in(Path::new(path), Path::new(closed)));
        assert_eq!(verdicts, [true, true, true, false, true, false]);
    }

    /// A home with the launcher's folders in it, a disk with the original game folder, and the
    /// description of a start there.
    fn layout(root: &Path, with_the_game_folders: bool) -> Sandbox {
        let home = root.join("home");
        let data = home.join(".local/share/launcher");
        // The launcher makes the data folder at its start, and what is in it at the game's first.
        for folder in [
            data.clone(),
            home.join(".config/launcher/themes"),
            home.join("Documents"),
            root.join("disk/original"),
            root.join("disk/recordings"),
            root.join("disk/mods"),
            root.join("run"),
        ] {
            fs::create_dir_all(folder).unwrap();
        }
        if with_the_game_folders {
            fs::create_dir_all(data.join("game/home")).unwrap();
            fs::create_dir_all(data.join("tools/own")).unwrap();
        }
        Sandbox {
            person_home: home.clone(),
            config: home.join(".config/launcher"),
            game: data.join("game"),
            saves: super::super::SaveMounts::default(),
            read_only: vec![data.join("tools"), root.join("disk/original")],
            extra: Vec::new(),
            controllers: Vec::new(),
            wayland: None,
            environment: Vec::new(),
            overrides: crate::engine::list::Overrides::strict(),
            program: PathBuf::from("/usr/bin/true"),
            arguments: Vec::new(),
        }
    }

    fn folder(path: impl Into<PathBuf>, writable: bool) -> super::super::ExtraFolder {
        super::super::ExtraFolder {
            path: path.into(),
            writable,
        }
    }

    #[test]
    fn check_before_the_start_answers_as_the_start_does() {
        let made = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(made.path()).unwrap();
        let sandbox = layout(&root, true);
        let home = &sandbox.person_home;
        std::os::unix::fs::symlink(home, root.join("disk/shortcut")).unwrap();
        std::os::unix::fs::symlink(home.join("Documents"), root.join("disk/recordings/planted"))
            .unwrap();
        let data = home.join(".local/share/launcher");
        let corpus = [
            vec![folder(root.join("gone"), false)],
            vec![folder("disk/mods", false)],
            vec![folder(root.join("disk/../disk/mods"), false)],
            vec![folder("/", false)],
            vec![folder(home.clone(), false)],
            vec![folder(root.clone(), false)],
            vec![folder(root.join("disk/shortcut"), false)],
            vec![folder(sandbox.config.clone(), false)],
            vec![folder(home.join(".config"), true)],
            vec![folder(sandbox.config.join("themes"), false)],
            vec![folder("/usr", true)],
            vec![folder("/usr/share", false)],
            vec![folder("/etc/ssl", false)],
            vec![folder("/dev/shm", true)],
            vec![folder("/proc/self", false)],
            vec![folder("/run", false)],
            vec![folder(root.join("disk/original"), true)],
            vec![folder(root.join("disk"), true)],
            vec![folder(data.clone(), true)],
            vec![folder(data.join("game/home"), false)],
            vec![folder(data.join("game/home"), true)],
            vec![folder(data.join("tools/own"), true)],
            vec![folder(data.join("tools/own"), false)],
            vec![folder(root.join("disk/mods"), true)],
            vec![folder(root.join("disk/mods"), false)],
            vec![
                folder(root.join("disk/recordings"), true),
                folder(root.join("disk/recordings/planted"), false),
            ],
        ];
        for extra in corpus {
            let sandbox = Sandbox {
                extra: extra.clone(),
                ..sandbox.clone()
            };
            let at_the_start = resolve(&sandbox, None).map(drop).map_err(|e| e.to_string());
            let before = check_extra(&sandbox);
            let first = before.iter().find_map(|verdict| verdict.as_ref().err());
            assert_eq!(
                first.map(ToString::to_string),
                at_the_start.err(),
                "{extra:?}"
            );
        }

        // The folder of the session's window socket.
        let session = root.join("session");
        fs::create_dir_all(&session).unwrap();
        let socket = session.join("wayland-0");
        let _listening = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let sandbox = Sandbox {
            extra: vec![folder(session.clone(), false)],
            wayland: Some(socket.clone()),
            ..sandbox
        };
        let at_the_start = resolve(&sandbox, Some(&wayland_socket(&socket).unwrap()))
            .map(drop)
            .map_err(|e| e.to_string());
        assert_eq!(
            at_the_start,
            Err(format!(
                "{} would show the game {}, which it must never see",
                session.display(),
                session.display()
            ))
        );
        let before: Vec<_> = check_extra(&sandbox)
            .into_iter()
            .map(|verdict| verdict.map_err(|e| e.to_string()))
            .collect();
        assert_eq!(before, [at_the_start]);
    }

    #[test]
    fn a_named_set_is_never_mounted_and_an_extra_covering_it_is_refused() {
        let made = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(made.path()).unwrap();
        let sandbox = layout(&root, true);
        let data = root.join("home/.local/share/launcher");
        let store = data.join("save-store");
        let title = store.join("0000A1B2");
        let named = title.join("named");
        let private = title.join("sets/larp");
        fs::create_dir_all(named.join("1/files")).unwrap();
        fs::create_dir_all(&private).unwrap();
        fs::create_dir_all(data.join("game/data")).unwrap();
        let mut active = sandbox.clone();
        active.saves.private = Some(private.clone());
        let mounts = resolve(&active, None).unwrap();
        assert!(mounts.iter().any(|mount| mount.real == private));
        assert!(mounts.iter().all(|mount| !mount.real.starts_with(&named)));
        let mut with_extra = sandbox;
        with_extra.extra = vec![folder(named.clone(), false)];
        let before = check_extra(&with_extra);
        assert_eq!(before.len(), 1);
        assert!(matches!(before[0], Err(Error::Protected { .. })));
        let at_start = resolve(&with_extra, None)
            .map(drop)
            .map_err(|error| error.to_string())
            .unwrap_err();
        assert_eq!(before[0].as_ref().unwrap_err().to_string(), at_start);
        assert!(!crate::engine::saves::private_mount(
            &store,
            &named.join("1")
        ));
        assert!(!crate::engine::saves::private_mount(&store, &named));
    }

    #[test]
    fn check_before_the_first_start_judges_the_game_folders_where_they_will_lie() {
        let made = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(made.path()).unwrap();
        let data = root.join("home/.local/share/launcher");
        let mut sandbox = layout(&root, false);
        sandbox.extra = vec![
            folder(data.clone(), true),
            folder(root.join("disk/mods"), true),
        ];
        let before: Vec<_> = check_extra(&sandbox)
            .into_iter()
            .map(|verdict| verdict.map_err(|e| e.to_string()))
            .collect();
        assert_eq!(
            before,
            [
                Err(format!(
                    "{} and {} overlap, and the game may write one of them",
                    data.display(),
                    data.join("game").display()
                )),
                Ok(())
            ]
        );
        layout(&root, true);
        let after: Vec<_> = check_extra(&sandbox)
            .into_iter()
            .map(|verdict| verdict.map_err(|e| e.to_string()))
            .collect();
        assert_eq!(after, before);
    }
}
