//! What a next start and its way back use, asked of the code that picks a start's files.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::path::{Component, Path};

use crate::engine::builds;
use crate::engine::fetch::Package;
use crate::engine::hardware::Card;
use crate::engine::setup;
use crate::engine::state::{self, Settings};
use crate::engine::update::Updates;

use super::{Context, Error, Part};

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
#[cfg(target_os = "windows")]
const PACKAGES: [&str; 3] = ["larp", "sdl3", "sixstar"];

/// Why the files of a start cannot be told.
pub(super) enum Failure {
    NoList,
    Usage(setup::FilesError),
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
        "sixstar" => Part::DownloadedUpdates,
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
    let listed = updates.with_lists(|lists| lists.current().builds.clone());
    for build in &listed {
        let key = builds::Source::of(build).key();
        let Ok(folder) = builds::folder_name(build, key) else {
            continue;
        };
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
        });
        builds.insert(
            folder,
            BuildFolder {
                slot: Some(slot),
                installed: true,
            },
        );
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
/// build, and the Proton the signed list names in place of one of their own.
fn recommended_choices(settings: &Settings) -> Settings {
    let mut recommended = settings.clone();
    recommended.build = None;
    recommended.proton = state::Proton::tested();
    recommended
}

#[cfg(target_os = "linux")]
fn current_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<setup::Files, setup::FilesError> {
    setup::Files::for_start_chosen(updates, card, settings, data_folder)
}

#[cfg(windows)]
fn current_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<setup::Files, setup::FilesError> {
    let _ = data_folder;
    setup::Files::for_start_chosen(updates, card, settings.build.as_deref(), &settings.sources)
}

#[cfg(target_os = "linux")]
fn before_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<Option<setup::Files>, setup::FilesError> {
    match setup::Files::for_start_before(updates, card, settings, data_folder) {
        None => Ok(None),
        Some(Ok(files)) => Ok(Some(files)),
        Some(Err(error)) => Err(error),
    }
}

#[cfg(windows)]
fn before_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<Option<setup::Files>, setup::FilesError> {
    let _ = data_folder;
    match setup::Files::for_start_before(updates, card, &settings.sources) {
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
