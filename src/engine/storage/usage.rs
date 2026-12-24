//! What a next start and its way back use, asked of the code that picks a start's files.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::path::{Component, Path};

use crate::engine::builds;
use crate::engine::fetch::{Package, Sha256};
use crate::engine::hardware::Card;
use crate::engine::setup;
use crate::engine::state::{self, Settings};
use crate::engine::update::Updates;

use super::{Context, Error, Part, TOOLS};

#[cfg(target_os = "linux")]
const PACKAGES: [&str; 7] = [
    "larp",
    "proton",
    "umu",
    "sdl3",
    "d3dcompiler",
    "runtime",
    "sixstar",
];
/// Windows' own packages, named apart from Linux's so a shared data folder keeps one of each.
#[cfg(target_os = "windows")]
const PACKAGES: [&str; 3] = ["larp-windows", "sdl3-windows", "sixstar-windows"];

/// Why the files of a start cannot be told.
pub(super) enum Failure {
    NoList,
    Usage(builds::StartError),
}

impl Failure {
    pub(super) fn into_error(self) -> Error {
        match self {
            Self::NoList => Error::NoList,
            Self::Usage(error) => Error::Usage(error),
        }
    }
}

/// The package folder `name` is, when a start fetches a package under that name.
pub(super) fn package(name: &str) -> Option<&'static str> {
    PACKAGES.iter().copied().find(|known| *known == name)
}

/// The part a package's used versions belong to.
pub(super) fn package_part(name: &str) -> Part {
    match name {
        "proton" | "runtime" => Part::Proton,
        "sixstar" | "sixstar-windows" => Part::DownloadedUpdates,
        _ => Part::GameData,
    }
}

/// The version of a build that is installed under its maker's folder.
#[derive(Debug, Clone)]
pub(super) struct BuildFolder {
    /// The folder name of the installed version; `None` when no version is installed or its
    /// folder cannot be told, and then the folder is kept whole.
    pub(super) slot: Option<String>,
    pub(super) installed: bool,
}

/// An installed managed build to name with its own size.
#[derive(Debug, Clone)]
pub(super) struct BuildRow {
    pub(super) folder: String,
    pub(super) slot: String,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) version: String,
    /// The repository of the link the larp comes from, for the larp of a person's repository.
    pub(super) repository: Option<String>,
}

/// What the next start and its way back use, by the layout of `tools/`.
#[derive(Debug)]
pub(super) struct Layout {
    pub(super) known: bool,
    used: BTreeMap<String, BTreeSet<String>>,
    builds: BTreeMap<String, BuildFolder>,
    /// The names of the larp's prepared folders (`tools/.setup/larp/`) that a next start or its
    /// way back uses.
    prepared: BTreeSet<String>,
    pub(super) installed: Vec<BuildRow>,
}

impl Layout {
    /// When the files of a start cannot be told, nothing is counted as unused or cleared.
    pub(super) fn unknown() -> Self {
        Self {
            known: false,
            used: BTreeMap::new(),
            builds: BTreeMap::new(),
            prepared: BTreeSet::new(),
            installed: Vec::new(),
        }
    }

    pub(super) fn is_used(&self, package: &str, version: &str) -> bool {
        self.used
            .get(package)
            .is_some_and(|versions| versions.contains(version))
    }

    pub(super) fn build(&self, folder: &str) -> Option<&BuildFolder> {
        self.builds.get(folder)
    }

    /// Whether a prepared larp folder of this name belongs to a next start or its way back.
    pub(super) fn uses_prepared(&self, name: &OsStr) -> bool {
        name.to_str()
            .is_some_and(|name| self.prepared.contains(name))
    }
}

/// Reads what the next start and its way back use under `data_folder`.
pub(super) fn layout(context: &Context<'_>, data_folder: &Path) -> Result<Layout, Failure> {
    let Some(updates) = context.updates else {
        return Err(Failure::NoList);
    };
    let current = current_files(updates, context.card, context.settings, data_folder)
        .map_err(Failure::Usage)?;
    let recommended = recommended_choices(context.settings);
    let official =
        current_files(updates, context.card, &recommended, data_folder).map_err(Failure::Usage)?;
    let way_back =
        before_files(updates, context.card, &recommended, data_folder).map_err(Failure::Usage)?;
    let mut used: BTreeMap<String, BTreeSet<String>> = PACKAGES
        .iter()
        .map(|name| ((*name).to_owned(), BTreeSet::new()))
        .collect();
    let mut chosen = None;
    add_packages(&mut used, data_folder, &current, &mut chosen);
    add_packages(&mut used, data_folder, &official, &mut chosen);
    if let Some(files) = &way_back {
        add_packages(&mut used, data_folder, files, &mut chosen);
    }
    let mut prepared = BTreeSet::new();
    add_prepared(&mut prepared, data_folder, &current);
    add_prepared(&mut prepared, data_folder, &official);
    if let Some(files) = &way_back {
        add_prepared(&mut prepared, data_folder, files);
    }

    let mut builds = BTreeMap::new();
    let mut installed = Vec::new();
    let mut known: Vec<Sha256> = Vec::new();
    let listed = updates.with_lists(|lists| lists.current().builds.clone());
    for build in &listed {
        let key = builds::Source::of(build).key();
        let Ok(folder) = builds::folder_name(build, key) else {
            continue;
        };
        known.push(key);
        match builds::installed_state(data_folder, build) {
            Ok(Some(found)) => {
                let parsed = build_slot(data_folder, &found.root);
                let slot = match parsed {
                    Some((found_folder, slot)) if found_folder == folder => {
                        installed.push(BuildRow {
                            folder: folder.clone(),
                            slot: slot.clone(),
                            id: build.id.clone(),
                            name: build.name.clone(),
                            version: found.version,
                            repository: None,
                        });
                        Some(slot)
                    }
                    _ => None,
                };
                builds.insert(
                    folder,
                    BuildFolder {
                        slot,
                        installed: true,
                    },
                );
            }
            Err(builds::UnreadableInstalled) => {
                // The record is there but cannot be read: which version is installed cannot be
                // told, so the folder stays whole and is never cleared.
                builds.insert(
                    folder,
                    BuildFolder {
                        slot: None,
                        installed: true,
                    },
                );
            }
            Ok(None) => {
                builds.insert(
                    folder,
                    BuildFolder {
                        slot: None,
                        installed: false,
                    },
                );
            }
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(found) = &chosen {
        known.push(found.source);
    }
    #[cfg(target_os = "linux")]
    if let Some(found) = chosen
        && let Some((folder, slot)) = build_slot(data_folder, &found.root)
        && !builds.contains_key(&folder)
    {
        installed.push(BuildRow {
            folder: folder.clone(),
            slot: slot.clone(),
            id: found.id.clone(),
            name: found.id.clone(),
            version: found.version.clone(),
            repository: builds::repository_of(data_folder, &found),
        });
        builds.insert(
            folder,
            BuildFolder {
                slot: Some(slot),
                installed: true,
            },
        );
    }
    // Installations no list or setting names any more, such as a larp from a repository link the
    // person removed: still theirs, named with their size and removed as any build is.
    for leftover in builds::unlisted(data_folder, &known) {
        let Some((folder, slot)) = build_slot(data_folder, &leftover.installed.root) else {
            continue;
        };
        if builds.contains_key(&folder) {
            continue;
        }
        let repository = builds::is_repository_larp(&leftover.installed)
            .then_some(leftover.build.repository.clone());
        installed.push(BuildRow {
            folder: folder.clone(),
            slot: slot.clone(),
            id: leftover.build.id,
            name: leftover.build.name,
            version: leftover.installed.version,
            repository,
        });
        builds.insert(
            folder,
            BuildFolder {
                slot: Some(slot),
                installed: true,
            },
        );
    }
    // A maker folder with no installed record yet is an unfinished download of a build: the
    // first download of the link that is set, or of one removed before it finished. Its work and
    // cut-off versions count as downloaded updates and clearing frees them, as for a listed build
    // not installed yet. A folder whose record is there and cannot be read stays whole.
    if let Ok(entries) = fs::read_dir(data_folder.join(TOOLS)) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(key) = name
                .strip_prefix("maker-")
                .and_then(|key| key.parse::<Sha256>().ok())
            else {
                continue;
            };
            if known.contains(&key)
                || builds.contains_key(&name)
                || builds::has_record(&entry.path())
            {
                continue;
            }
            builds.insert(
                name,
                BuildFolder {
                    slot: None,
                    installed: false,
                },
            );
        }
    }

    Ok(Layout {
        known: true,
        used,
        builds,
        prepared,
        installed,
    })
}

/// Adds the prepared larp folder a start of `files` uses, when one can be named.
#[cfg(target_os = "linux")]
fn add_prepared(prepared: &mut BTreeSet<String>, _data_folder: &Path, files: &setup::Files) {
    prepared.insert(format!("{}+{}", files.larp.version, files.sdl3.version));
}

/// Adds the prepared larp folder a start of `files` uses, when one can be named.
#[cfg(windows)]
fn add_prepared(prepared: &mut BTreeSet<String>, data_folder: &Path, files: &setup::Files) {
    if let Some(name) = setup::prepared_larp(data_folder, files)
        .file_name()
        .and_then(OsStr::to_str)
    {
        prepared.insert(name.to_owned());
    }
}

/// The choices a person goes back to in one click: larp's official release in place of a chosen
/// build or a repository link's larp, and the Proton the signed list names in place of one of
/// their own.
fn recommended_choices(settings: &Settings) -> Settings {
    let mut recommended = settings.clone();
    recommended.build = None;
    recommended.proton = state::Proton::tested();
    recommended.sources.clear_larp_repository();
    recommended
}

/// Whether `error` is a repository link whose larp cannot start here: what does not depend on
/// that larp is still shown and cleared.
fn link_refused(error: &builds::StartError) -> bool {
    matches!(
        error,
        builds::StartError::LarpNotInstalled { .. }
            | builds::StartError::LarpIncomplete { .. }
            | builds::StartError::LarpNotConfirmed { .. }
            | builds::StartError::LarpUnsupported { .. }
    )
}

/// Whether `error` is a chosen build whose files are damaged: Storage still counts it as the
/// installed build it is, so what does not depend on its files is shown and cleared.
#[cfg(target_os = "linux")]
fn build_incomplete(error: &builds::StartError) -> bool {
    matches!(
        error,
        builds::StartError::Files(setup::FilesError::BuildIncomplete { .. })
    )
}

/// Windows starts no build of the signed list yet, so none can be damaged here.
#[cfg(not(target_os = "linux"))]
fn build_incomplete(_error: &builds::StartError) -> bool {
    false
}

/// `settings` without the repository link, for what does not depend on the link's larp.
fn without_link(settings: &Settings) -> Settings {
    let mut without = settings.clone();
    without.sources.clear_larp_repository();
    without
}

/// `settings` without the chosen build, and without a repository link the chosen build hid, for
/// what does not depend on the damaged build's files.
fn without_build(settings: &Settings) -> Settings {
    let mut without = settings.clone();
    without.build = None;
    without.sources.clear_larp_repository();
    without
}

fn current_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<setup::Files, builds::StartError> {
    match builds::start_files(updates, card, settings, data_folder) {
        Err(error) if build_incomplete(&error) => {
            builds::start_files(updates, card, &without_build(settings), data_folder)
        }
        Err(error) if link_refused(&error) => {
            builds::start_files(updates, card, &without_link(settings), data_folder)
        }
        other => other,
    }
}

fn before_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<Option<setup::Files>, builds::StartError> {
    let retry = |settings: &Settings| match builds::start_files_before(
        updates,
        card,
        settings,
        data_folder,
    ) {
        None => Ok(None),
        Some(Ok(files)) => Ok(Some(files)),
        Some(Err(error)) => Err(error),
    };
    match builds::start_files_before(updates, card, settings, data_folder) {
        Some(Err(error)) if build_incomplete(&error) => retry(&without_build(settings)),
        Some(Err(error)) if link_refused(&error) => retry(&without_link(settings)),
        None => Ok(None),
        Some(Ok(files)) => Ok(Some(files)),
        Some(Err(error)) => Err(error),
    }
}

/// `path` without links, or as it is where it cannot be followed.
#[cfg(target_os = "linux")]
fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_missing| path.to_owned())
}

#[cfg(target_os = "linux")]
fn add_packages(
    used: &mut BTreeMap<String, BTreeSet<String>>,
    data_folder: &Path,
    files: &setup::Files,
    chosen: &mut Option<builds::Installed>,
) {
    let setup::Files {
        larp,
        build,
        proton,
        umu,
        sdl3,
        shader_compiler,
        runtime,
        overrides: _,
    } = files;
    if let Some(installed) = build {
        *chosen = Some(installed.clone());
    }
    add(used, larp);
    match proton {
        setup::Proton::Download(package) => add(used, package),
        setup::Proton::Installed(path) => {
            // One Steam lists through a link can lie in the data folder, and its path has no links.
            if let Some((package, version)) = build_slot(&real(data_folder), &real(path)) {
                used.entry(package).or_default().insert(version);
            }
        }
    }
    add(used, umu);
    add(used, sdl3);
    add(used, shader_compiler);
    add(used, runtime);
}

#[cfg(windows)]
fn add_packages(
    used: &mut BTreeMap<String, BTreeSet<String>>,
    _data_folder: &Path,
    files: &setup::Files,
    chosen: &mut Option<builds::Installed>,
) {
    let _ = chosen;
    let setup::Files { larp, sdl3, .. } = files;
    add(used, larp);
    add(used, sdl3);
}

fn add(used: &mut BTreeMap<String, BTreeSet<String>>, package: &Package) {
    used.entry(package.name.clone())
        .or_default()
        .insert(package.version.clone());
}

/// The maker's folder and the installed version's folder of an installed build, from the root of
/// its release below `data/tools`.
fn build_slot(data: &Path, root: &Path) -> Option<(String, String)> {
    let inside = root.strip_prefix(data.join("tools")).ok()?;
    let mut parts = inside.components();
    let Component::Normal(folder) = parts.next()? else {
        return None;
    };
    let Component::Normal(slot) = parts.next()? else {
        return None;
    };
    Some((folder.to_str()?.to_owned(), slot.to_str()?.to_owned()))
}
