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
    if name == "direct3d" {
        return Some("direct3d");
    }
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
    /// The folder names of the versions that stay: the version in use, and an unpacked version
    /// that waits for its program pick. Empty when which version is installed cannot be told,
    /// and then the folder is kept whole.
    pub(super) slots: Vec<String>,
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
                let slots = match parsed {
                    Some((found_folder, slot)) if found_folder == folder => {
                        installed.push(BuildRow {
                            folder: folder.clone(),
                            slot: slot.clone(),
                            id: build.id.clone(),
                            name: build.name.clone(),
                            version: found.version,
                            repository: None,
                        });
                        vec![slot]
                    }
                    _ => Vec::new(),
                };
                builds.insert(
                    folder,
                    BuildFolder {
                        slots,
                        installed: true,
                    },
                );
            }
            Err(_) => {
                // The record is there but cannot be read: which version is installed cannot be
                // told, so the folder stays whole and is never cleared.
                builds.insert(
                    folder,
                    BuildFolder {
                        slots: Vec::new(),
                        installed: true,
                    },
                );
            }
            Ok(None) => {
                builds.insert(
                    folder,
                    BuildFolder {
                        slots: Vec::new(),
                        installed: false,
                    },
                );
            }
        }
    }
    // The own builds the settings read: each is counted to its build with the version in use and
    // an unpacked version waiting for its program pick, which is never cleared as a leftover.
    for entry in context.settings.own_builds.iter() {
        let Some(build) = entry.build() else {
            continue;
        };
        let key = builds::Source::of(&build).key();
        let Ok(folder) = builds::folder_name(&build, key) else {
            continue;
        };
        known.push(key);
        let mut slots = Vec::new();
        let mut installed_rows = false;
        match builds::installed_state(data_folder, &build) {
            Ok(Some(found)) => {
                installed_rows = true;
                if let Some((found_folder, slot)) = build_slot(data_folder, &found.root)
                    && found_folder == folder
                {
                    slots.push(slot.clone());
                    installed.push(BuildRow {
                        folder: folder.clone(),
                        slot,
                        id: build.id.clone(),
                        name: entry.name(),
                        version: found.version.clone(),
                        repository: Some(entry.repository.clone()),
                    });
                }
            }
            Err(_) => {
                // Which version is in use cannot be told: the folder stays whole.
                builds.insert(
                    folder,
                    BuildFolder {
                        slots: Vec::new(),
                        installed: true,
                    },
                );
                continue;
            }
            Ok(None) => {}
        }
        if let Some((slot, version)) = builds::pending_of(data_folder, &build) {
            installed_rows = true;
            if !slots.contains(&slot) {
                slots.push(slot.clone());
                installed.push(BuildRow {
                    folder: folder.clone(),
                    slot,
                    id: build.id.clone(),
                    name: entry.name(),
                    version,
                    repository: Some(entry.repository.clone()),
                });
            }
        }
        builds.insert(
            folder,
            BuildFolder {
                slots,
                installed: installed_rows,
            },
        );
    }
    #[cfg(any(target_os = "linux", windows))]
    if let Some(found) = &chosen {
        known.push(found.source);
    }
    if let Some(found) = chosen
        && let Some((folder, slot)) = build_slot(data_folder, &found.root)
        && !builds.contains_key(&folder)
    {
        #[cfg(target_os = "linux")]
        let repository = builds::repository_of(data_folder, &found);
        #[cfg(not(target_os = "linux"))]
        let repository = None;
        installed.push(BuildRow {
            folder: folder.clone(),
            slot: slot.clone(),
            id: found.id.clone(),
            name: builds::installed_name(&found).unwrap_or_else(|| found.id.clone()),
            version: found.version.clone(),
            repository,
        });
        builds.insert(
            folder,
            BuildFolder {
                slots: vec![slot],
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
        let waiting = builds::waiting_slot(&data_folder.join(TOOLS).join(&folder));
        builds.insert(
            folder,
            BuildFolder {
                slots: std::iter::once(slot).chain(waiting).collect(),
                installed: true,
            },
        );
    }
    // A maker folder with no installed record yet is an unfinished download of a build: the
    // first download of one not installed yet, or of one removed before it finished. Its work and
    // cut-off versions count as downloaded updates and clearing frees them, as for a listed build
    // not installed yet. A folder whose record is there and cannot be read stays whole.
    if let Ok(entries) = fs::read_dir(data_folder.join(TOOLS)) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(digits) = name.strip_prefix("maker-") else {
                continue;
            };
            if !builds::is_folder_key(digits) {
                continue;
            }
            let known_source = known.iter().any(|key| builds::folder_key(*key) == digits);
            if known_source || builds.contains_key(&name) || builds::has_record(&entry.path()) {
                continue;
            }
            let slots: Vec<String> = builds::waiting_slot(&entry.path()).into_iter().collect();
            builds.insert(
                name,
                BuildFolder {
                    installed: !slots.is_empty(),
                    slots,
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
    if let Some(path) = setup::prepared_larp(data_folder, files)
        && let Some(name) = path.file_name().and_then(OsStr::to_str)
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

/// Whether `error` is a chosen build that cannot give a start: its files are damaged, the list calls
/// it malware, or broken before the person's yes, or it is an own build whose entry lacks the
/// person's yes, its program or its installation. Storage still counts what does not depend on it
/// and clears the rest, and the build's own files count as its own. One that is not installed tells
/// which folder is its own by the source the person confirmed.
fn build_unusable(error: &builds::StartError, settings: &Settings) -> bool {
    match error {
        builds::StartError::Files(
            setup::FilesError::BuildIncomplete { .. }
            | setup::FilesError::BuildNotConfirmed { .. }
            | setup::FilesError::BuildBlocked { .. }
            | setup::FilesError::BuildBroken { .. },
        ) => true,
        builds::StartError::Files(setup::FilesError::BuildNotInstalled { id, .. }) => {
            builds::is_own_id(id) || settings.warned_sources.contains_key(id)
        }
        builds::StartError::Files(_) => false,
    }
}

/// `settings` without the chosen build, for what does not depend on the unusable build's files.
fn without_build(settings: &Settings) -> Settings {
    let mut without = settings.clone();
    without.build = None;
    without
}

fn current_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<setup::Files, builds::StartError> {
    match builds::start_files(updates, card, settings, data_folder) {
        Err(error) if build_unusable(&error, settings) => {
            builds::start_files(updates, card, &without_build(settings), data_folder)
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
        Some(Err(error)) if build_unusable(&error, settings) => retry(&without_build(settings)),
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
    let setup::Files {
        larp, build, sdl3, ..
    } = files;
    if let Some(installed) = build {
        *chosen = Some(installed.clone());
    }
    if let Some(larp) = larp {
        add(used, larp);
    }
    add(used, sdl3);
    if let Some(direct3d) = &files.direct3d {
        add(used, direct3d);
    }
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
