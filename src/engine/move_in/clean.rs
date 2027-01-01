//! The clean-up: what another port left on the computer after BRING OVER, in three parts, and the
//! way of the chosen parts into the recycle bin.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

use self::PartKind::{Rest, SavesAndMods, ShaderCache};
use super::places::{Homes, Program, expand, named_folders};
use super::recycle;
use super::sources::{Gray, ModsFolder, ZERO_CONFIG, scan_mods};
use crate::engine::mods::Store;
use crate::engine::saves::{Held, Saves};
use crate::engine::state::{DataFolder, Settings};

/// One of the three parts of a port's leftovers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    SavesAndMods,
    ShaderCache,
    Rest,
}

/// Why a part stays where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// PLACEHOLDER(copy): <source> has a save that SixStar doesn't have. Bring it over first.
    SaveNotHeld,
    /// PLACEHOLDER(copy): shared with another launcher
    Shared,
    /// PLACEHOLDER(copy): this folder holds the game or SixStar, or lies in one of them
    Protected,
    /// PLACEHOLDER(copy): <source> is running
    Running,
    /// PLACEHOLDER(copy): The recycle bin can't take this. Open the folder and delete it yourself.
    NoBin,
}

/// One part of a port's leftovers: its paths, worked out once, and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub kind: PartKind,
    pub paths: Vec<PathBuf>,
    pub bytes: u64,
    pub gray: Option<Refusal>,
    pub checked: bool,
    /// How many older copies of its saves the port made, which nobody compared.
    pub older: usize,
    /// The mods of this part that SixStar does not hold.
    pub unheld_mods: Vec<String>,
}

/// What is left of one port that BRING OVER took something from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub name: String,
    pub program: Program,
    /// The folder the person unpacked or a settings file named: OPEN FOLDER, never cleaned.
    pub port: Option<PathBuf>,
    /// What lies in the port's own folders, in the question's order, without an empty part.
    pub parts: Vec<Part>,
    /// The bytes of everything left.
    pub bytes: u64,
}

/// How one part ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Moved to the recycle bin.
    Binned,
    /// The shader cache, deleted for good.
    Deleted,
    /// Left where it is, whole.
    Refused(Refusal),
    /// Stopped halfway; what is left stands in its row again.
    Failed,
}

/// What became of one chosen part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    /// The port's name.
    pub name: String,
    pub kind: PartKind,
    pub end: End,
    /// The bytes that went; of a part in the recycle bin, those that emptying it frees.
    pub bytes: u64,
}

/// Stands for the own folder itself among its caches: all of it is shader cache.
const WHOLE: &str = "*";

/// Each port's own folders, a port's rows side by side, and the shader caches below each.
#[cfg(target_os = "linux")]
const OWN: &[(Program, &str, &[&str])] = &[
    (Program::Larp, "d:larp", &[]),
    (Program::Larp, "x:larp", &[WHOLE]),
    (Program::Vodka, "d:vodka", &[]),
    (Program::Vodka, "c:vodka", &[]),
    (Program::Vodka, "x:vodka", &[WHOLE]),
    (Program::Victory, "d:VIctoryBogdy", &[]),
    (Program::Suspect, "d:Suspect", &[]),
];

#[cfg(windows)]
const OWN: &[(Program, &str, &[&str])] = &[
    (Program::Larp, "d:larp", &["cache"]),
    (Program::Vodka, "c:app.skuza.vodka", &["cache"]),
    (Program::Vodka, "d:VodkaContinued", &["Native/cache"]),
    (Program::VodkaRdna, "c:app.vglalala.vodka-rdna", &["cache"]),
    (Program::Tequila, "c:app.tequila.launcher", &["cache"]),
    (
        Program::Victory,
        "d:VIctoryBogdy",
        &["bogdy-cache", "cache", "amd-preload-v1/cache"],
    ),
    (Program::Victory, "d:VIctoryBogdy-NVIDIA", &[]),
    (Program::Victory, "d:bogdy", &[]),
    (Program::Victory, "d:victory", &[]),
    (Program::Gimzzy, "c:GimzzyLarp", &["cache"]),
    (
        Program::Suspect,
        "d:Suspect",
        &["suspect-cache", "suspect-cache-2", "suspect-cache-native"],
    ),
    (Program::Suspect, "d:VIctorySuspect", &[]),
    (Program::Lmb, "d:larp-more-better", &[WHOLE]),
    (Program::Lmb, "d:larp-epoch3-frontier", &[WHOLE]),
    (Program::Lmb, "d:LarpLauncher", &[]),
    (Program::Darner, "d:darner", &["cache"]),
    (Program::FoxHound, "d:foxhound", &["cache"]),
];

/// What is left of every port that BRING OVER took something from, and whether each part may go.
/// Like [`clean`] it reads every save there is: for a worker, never the window's thread.
pub fn left_over(homes: &Homes, data: &DataFolder, settings: &Settings) -> Vec<Leftover> {
    let look = Look::new(homes, data, settings);
    let mut ports: Vec<Leftover> = Vec::new();
    for kept in &settings.brought_over {
        let port = kept.port.clone().filter(|port| port.is_dir());
        // The own folders of a port that plays from a port folder may belong to another source of
        // that port, which nobody brought over. Larp More Better alone keeps no saves in its own.
        let cleans = kept.port.is_none() || kept.program == Program::Lmb;
        let cleaned = |known: &Leftover| known.program == kept.program && !known.parts.is_empty();
        let mut parts = Vec::new();
        if cleans && !ports.iter().any(cleaned) {
            let found = Found::of(homes, kept.program);
            let blocked = look.blocked(kept.program, port.as_deref(), &found);
            let kinds = [SavesAndMods, ShaderCache, Rest].into_iter();
            parts.extend(kinds.filter_map(|kind| look.part(kind, &found, blocked)));
        }
        let shown = port.is_none() || ports.iter().any(|known| known.port == port);
        if shown && parts.is_empty() {
            continue;
        }
        let bytes = parts.iter().map(|part| part.bytes).sum::<u64>();
        ports.push(Leftover {
            name: kept.name.clone(),
            program: kept.program,
            bytes: bytes + port.as_deref().map_or(0, |port| size(&files(port))),
            port,
            parts,
        });
    }
    ports
}

/// Moves the checked parts of `plan` to the recycle bin and deletes the shader caches for good.
/// Each part is looked at anew directly before it goes.
pub fn clean(
    homes: &Homes,
    data: &DataFolder,
    settings: &Settings,
    plan: &[Leftover],
) -> Vec<Done> {
    clean_watched(homes, data, settings, plan, &mut |_| {})
}

/// As [`clean`]; `moving` hears each path between the look and its move.
pub(super) fn clean_watched(
    homes: &Homes,
    data: &DataFolder,
    settings: &Settings,
    plan: &[Leftover],
    moving: &mut dyn FnMut(&Path),
) -> Vec<Done> {
    let mut done = Vec::new();
    for port in plan {
        // The saves go last: whatever stops the clean-up before them leaves them.
        for kind in [ShaderCache, Rest, SavesAndMods] {
            let chosen = |part: &&Part| part.kind == kind && part.checked && part.gray.is_none();
            let Some(part) = port.parts.iter().find(chosen) else {
                continue;
            };
            // Before the look, so that a change during it counts too.
            let mut going = part.paths.iter().map(|path| (path, files(path))).collect();
            let look = Look::new(homes, data, settings);
            let end = look.take(port, kind, &mut going, moving);
            let bytes = match end {
                End::Binned | End::Deleted => going.iter().map(|(_, files)| size(files)).sum(),
                End::Refused(_) | End::Failed => 0,
            };
            done.push(Done {
                name: port.name.clone(),
                kind,
                end,
                bytes,
            });
        }
    }
    done
}

/// One look at the computer: what the guards compare a port's own folders with.
struct Look<'a> {
    homes: &'a Homes,
    data: &'a DataFolder,
    settings: &'a Settings,
    /// The game's folder, SixStar's own and the extra folders.
    protected: Vec<PathBuf>,
    /// The folders each port plays from through a link or its settings file.
    used: Vec<(Program, PathBuf)>,
    /// SixStar's sets and backups, read for the first story slot; `None` where that failed.
    held: OnceCell<Option<Held>>,
}

/// A path that goes, and its files as they were before the look.
type Going<'a> = (&'a PathBuf, Vec<Stamp>);

impl<'a> Look<'a> {
    fn new(homes: &'a Homes, data: &'a DataFolder, settings: &'a Settings) -> Self {
        let mut protected = homes.sixstar().to_vec();
        protected.push(data.path().to_owned());
        protected.extend(settings.other_data_folders(data.path()));
        protected.extend(settings.game_folder.clone());
        protected.extend(settings.game_exe.clone());
        let extra = settings.extra_folders.iter();
        protected.extend(extra.map(|extra| extra.path.clone()));
        let mut used = named_folders(homes);
        for rows in OWN.chunk_by(|one, next| one.0 == next.0) {
            let links = Found::of(homes, rows[0].0).links;
            used.extend(links.into_iter().map(|link| (rows[0].0, link)));
        }
        for path in protected
            .iter_mut()
            .chain(used.iter_mut().map(|(_, path)| path))
        {
            *path = resolved(path);
        }
        Self {
            homes,
            data,
            settings,
            protected,
            used,
            held: OnceCell::new(),
        }
    }

    /// Why nothing in the own folders of `program` may go.
    fn blocked(&self, program: Program, port: Option<&Path>, found: &Found) -> Option<Refusal> {
        let mut folders = found.folders.clone();
        let holds = |path: &Path| folders.iter().any(|own| path.starts_with(own));
        let plays = |(by, path): &(Program, PathBuf)| *by != program && holds(path);
        let mounted = mounts().iter().any(|mount| holds(mount));
        if mounted || !found.links.is_empty() || self.used.iter().any(plays) {
            return Some(Refusal::Shared);
        }
        let inside = |path: &Path| folders.iter().any(|own| own.starts_with(path));
        let mut protected = self.protected.iter();
        if protected.any(|path| holds(path) || inside(path)) {
            return Some(Refusal::Protected);
        }
        folders.extend(port.map(resolved));
        in_use(&folders).then_some(Refusal::Running)
    }

    fn part(&self, kind: PartKind, found: &Found, blocked: Option<Refusal>) -> Option<Part> {
        let (compared, older) = match kind {
            SavesAndMods => (&found.saves, found.older.as_slice()),
            ShaderCache => (&found.cache, [].as_slice()),
            Rest => (&found.rest, [].as_slice()),
        };
        let paths: Vec<PathBuf> = compared.iter().chain(older).cloned().collect();
        if paths.is_empty() {
            return None;
        }
        let bytes = paths.iter().map(|path| size(&files(path))).sum();
        let lacks = || compared.iter().any(|path| self.lacks(path));
        let full = |path: &PathBuf| recycle::room(self.homes, path) < bytes;
        let no_bin = || kind != ShaderCache && paths.iter().any(full);
        let gray = blocked
            .or_else(|| lacks().then_some(Refusal::SaveNotHeld))
            .or_else(|| no_bin().then_some(Refusal::NoBin));
        Some(Part {
            kind,
            bytes,
            gray,
            checked: gray.is_none(),
            older: older.iter().map(|path| copies(path)).sum(),
            unheld_mods: self.unheld_mods(&paths),
            paths,
        })
    }

    /// Whether a story slot at or below `path` is missing in SixStar. What cannot be read is.
    fn lacks(&self, path: &Path) -> bool {
        let Ok(all) = walk(path) else {
            return true;
        };
        let passed = |name: &str| is_older(name) || name == ZERO_CONFIG;
        all.iter().any(|(at, meta)| {
            let mut above = at.ancestors().take_while(|above| above.starts_with(path));
            if !meta.is_dir() || !is_slot(&lower(at)) || above.any(|above| passed(&lower(above))) {
                return false;
            }
            let saves = at.ancestors().find(|above| lower(above) == "saves");
            let storage = saves.map(|saves| saves.with_file_name("storage"));
            let storage = storage.filter(|storage| storage.exists());
            let held = self.held.get_or_init(|| {
                let saves = Saves::open(self.data.clone(), self.settings);
                saves.and_then(|saves| saves.held()).ok()
            });
            let holds = |held: &Held| held.holds(at, storage.as_deref());
            !held.as_ref().is_some_and(holds)
        })
    }

    /// The mods below the `mods` folders among `paths` that SixStar does not hold.
    fn unheld_mods(&self, paths: &[PathBuf]) -> Vec<String> {
        let mut folders = Vec::new();
        for mods in paths.iter().filter(|path| lower(path) == "mods") {
            folders.extend([mods.clone(), mods.join("local")]);
            folders.extend(children(&mods.join("own")));
        }
        let folders: Vec<ModsFolder> = folders.into_iter().map(ModsFolder::plain).collect();
        let store = Store::read(self.data.path()).unwrap_or_default();
        let (rows, _) = scan_mods(0, "", &folders, &store, &mut BTreeSet::new());
        let unheld = rows.into_iter().filter(|row| row.gray != Some(Gray::Held));
        unheld.map(|row| row.name).collect()
    }

    /// Takes the part `kind` of `port` away: of `going`, what still belongs to that part.
    fn take(
        &self,
        port: &Leftover,
        kind: PartKind,
        going: &mut Vec<Going<'_>>,
        moving: &mut dyn FnMut(&Path),
    ) -> End {
        let found = Found::of(self.homes, port.program);
        let blocked = self.blocked(port.program, port.port.as_deref(), &found);
        let now = match self.part(kind, &found, blocked) {
            Some(Part {
                gray: Some(refusal),
                ..
            }) => return End::Refused(refusal),
            Some(part) => part.paths,
            None => Vec::new(),
        };
        going.retain(|(path, _)| {
            now.iter().any(|at| path.starts_with(at)) && fs::symlink_metadata(path).is_ok()
        });
        if kind != ShaderCache {
            let end = self.bin(kind, going, moving);
            if end != End::Binned {
                return end;
            }
        } else if !going.iter().all(|(path, _)| remove(path).is_ok()) {
            return End::Failed;
        }
        for (path, _) in going {
            let own = |above: &&Path| found.folders.iter().any(|own| above.starts_with(own));
            for emptied in path.ancestors().skip(1).take_while(own) {
                if fs::remove_dir(emptied).is_err() {
                    break;
                }
            }
        }
        if kind == ShaderCache {
            End::Deleted
        } else {
            End::Binned
        }
    }

    /// Moves each of `going` to the recycle bin, or none of them: what went comes back when the bin
    /// refuses a later one, or when a save was written since the look that compared it.
    fn bin(&self, kind: PartKind, going: &[Going<'_>], moving: &mut dyn FnMut(&Path)) -> End {
        let mut gone = Vec::new();
        let mut end = End::Binned;
        for (path, before) in going {
            moving(path);
            match recycle::recycle(self.homes, path) {
                Ok(place) if fs::symlink_metadata(&place).is_ok() => {
                    if kind == SavesAndMods && files(&place) != *before {
                        end = End::Refused(Refusal::SaveNotHeld);
                    }
                    gone.push((place, path));
                }
                Err(_) if fs::symlink_metadata(path).is_ok() => {
                    end = End::Refused(Refusal::NoBin);
                }
                Ok(_) | Err(_) => end = End::Failed,
            }
            if end != End::Binned {
                break;
            }
        }
        if end != End::Binned {
            for (place, path) in gone.iter().rev() {
                if recycle::put_back(place, path).is_err() {
                    end = End::Failed;
                }
            }
        }
        end
    }
}

/// What a port's own folders hold, sorted into the three parts.
#[derive(Default)]
struct Found {
    /// The own folders, resolved.
    folders: Vec<PathBuf>,
    saves: Vec<PathBuf>,
    /// The port's own older copies of its saves.
    older: Vec<PathBuf>,
    cache: Vec<PathBuf>,
    rest: Vec<PathBuf>,
    /// The links that lead to saves another program may play with.
    links: Vec<PathBuf>,
}

impl Found {
    fn of(homes: &Homes, program: Program) -> Self {
        let mut found = Self::default();
        for (_, text, caches) in OWN.iter().filter(|row| row.0 == program) {
            for path in expand(homes, text) {
                let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                    continue;
                };
                let own = resolved(parent).join(name);
                if fs::symlink_metadata(&own).is_err() {
                    continue;
                }
                found.folders.push(resolved(&own));
                if caches.contains(&WHOLE) {
                    found.cache.push(own);
                } else if own.is_symlink() {
                    found.links.push(own.clone());
                    found.rest.push(own);
                } else if !found.sort(&own, &own, caches) {
                    found.rest.push(own);
                }
            }
        }
        found
    }

    /// Sorts what lies in the folder `dir` of the own folder `own`, and answers whether any of it
    /// keeps `dir` from going whole with "The rest".
    fn sort(&mut self, own: &Path, dir: &Path, caches: &[&str]) -> bool {
        let mut plain = Vec::new();
        let mut split = false;
        for path in children(dir) {
            let place = path.strip_prefix(own).unwrap_or(&path);
            let lowered = PathBuf::from(place.to_string_lossy().to_lowercase());
            let name = lower(&path);
            let link = path.is_symlink();
            if link && leads_to_saves(&name) {
                self.links.push(path.clone());
            }
            if caches.iter().any(|cache| place == Path::new(cache)) {
                self.cache.push(path);
            } else if own.ends_with("larp") && lowered == Path::new("mods") {
                // larp loads the mods in it under SixStar too: it is in no part.
            } else if is_older(&name) || LAUNCHER_COPIES.iter().any(|at| lowered == Path::new(at)) {
                self.older.push(path);
            } else if matches!(name.as_str(), "saves" | "storage" | "profiles" | "mods") {
                if name == "profiles" {
                    let players = children(&path);
                    let real = players.iter().filter(|player| !player.is_symlink());
                    let inside = real.flat_map(|player| children(player));
                    let all = inside.chain(players.iter().cloned());
                    self.links.extend(all.filter(|path| path.is_symlink()));
                }
                self.saves.push(path);
            } else if link || !path.is_dir() || !self.sort(own, &path, caches) {
                plain.push(path);
                continue;
            }
            split = true;
        }
        if split {
            self.rest.append(&mut plain);
        }
        split
    }
}

/// VIctory's own older copies of saves, as places in its own folder.
const LAUNCHER_COPIES: [&str; 3] = [
    "launcher/saves",
    "launcher/saves-native",
    "launcher/restore-previous",
];

/// Whether a folder of this lower-case name holds a port's own older copies of its saves.
fn is_older(name: &str) -> bool {
    name.starts_with("saves-backup-") || matches!(name, "save-backups" | "backups" | "exports")
}

/// How many older copies lie at `path`.
fn copies(path: &Path) -> usize {
    if lower(path).starts_with("saves-backup-") {
        1
    } else {
        children(path).len()
    }
}

/// Whether a folder of this lower-case name is a story slot, a renamed copy of one included.
fn is_slot(name: &str) -> bool {
    name.strip_prefix("sarc")
        .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_digit()))
}

/// Whether a link of this lower-case name shares a data, title, `saves` or `storage` folder.
fn leads_to_saves(name: &str) -> bool {
    matches!(name, "data" | "saves" | "storage" | "profiles")
        || (name.len() == 8 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// The last part of `path` in lower case: Windows finds a folder by its name in any case.
fn lower(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().to_lowercase()
}

/// `path` with every link followed, or as it is where nothing lies.
fn resolved(path: &Path) -> PathBuf {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    #[cfg(windows)]
    let path = crate::engine::state::without_verbatim(path);
    path
}

/// What lies directly in `folder`, sorted.
fn children(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut paths: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    paths.sort_unstable();
    paths
}

/// Everything at and below `path`, links not followed.
fn walk(path: &Path) -> io::Result<Vec<(PathBuf, fs::Metadata)>> {
    let mut found = Vec::new();
    let mut todo = vec![path.to_owned()];
    while let Some(at) = todo.pop() {
        let meta = fs::symlink_metadata(&at)?;
        if meta.is_dir() {
            for entry in fs::read_dir(&at)? {
                todo.push(entry?.path());
            }
        }
        found.push((at, meta));
    }
    Ok(found)
}

/// A file below some path: its place there, its size and its last change.
type Stamp = (PathBuf, u64, Option<SystemTime>);

/// The files at and below `path`; none when it cannot be read whole.
fn files(path: &Path) -> Vec<Stamp> {
    let mut files = Vec::new();
    for (at, meta) in walk(path).unwrap_or_default() {
        if !meta.is_dir() {
            let place = at.strip_prefix(path).unwrap_or(&at).to_owned();
            files.push((place, meta.len(), meta.modified().ok()));
        }
    }
    files.sort_unstable();
    files
}

fn size(files: &[Stamp]) -> u64 {
    files.iter().map(|(_, bytes, _)| bytes).sum()
}

/// Deletes what lies at `path` for good; a link goes as a link.
fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() == io::ErrorKind::NotADirectory => fs::remove_file(path),
        other => other,
    }
}

/// The folders something is mounted at: a folder of the game or of another disk may show there
/// without a link, and would go with the folder around it.
#[cfg(target_os = "linux")]
fn mounts() -> Vec<PathBuf> {
    let table = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let places = table.lines().filter_map(|line| line.split(' ').nth(4));
    places
        .map(|place| place.replace("\\040", " ").into())
        .collect()
}

/// A mounted folder is a link to Windows.
#[cfg(windows)]
fn mounts() -> [PathBuf; 0] {
    []
}

/// Whether a program out of `folders` runs, or has a file in them open: a port in Wine runs Wine's
/// program, not its own.
#[cfg(target_os = "linux")]
fn in_use(folders: &[PathBuf]) -> bool {
    let inside = |link: PathBuf| {
        fs::read_link(link).is_ok_and(|at| folders.iter().any(|folder| at.starts_with(folder)))
    };
    children(Path::new("/proc")).into_iter().any(|process| {
        inside(process.join("exe")) || children(&process.join("fd")).into_iter().any(inside)
    })
}

/// Whether a program out of `folders` runs; Windows itself moves no folder with an open file.
#[cfg(windows)]
fn in_use(folders: &[PathBuf]) -> bool {
    let Ok(programs) = crate::windows::programs() else {
        return true;
    };
    programs.iter().any(|program| {
        let program = resolved(program);
        folders.iter().any(|folder| program.starts_with(folder))
    })
}
