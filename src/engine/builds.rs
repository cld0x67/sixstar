//! Builds beside larp's official release, each from its maker's newest release in the repository
//! the signed list names, and the larp from the repository link the person typed.
//!
//! A source has its own `tools/maker-<digest>/`, including unfinished downloads. Its
//! `.installed.json` names the source, the version in use and the name the list gave it when it
//! was installed. Only a complete version with the
//! selected executable replaces it, with one rename. A maker's checksums protect transfers,
//! not against the maker: the signed list pins no digest for these downloads, and the larp of a
//! person's repository is only bound by the size and digest its API announces.

pub mod own;
mod release;

pub use own::{
    FileRule, OwnBuild, OwnBuilds, OwnChoice, OwnFile, OwnLookup, fits, is_own_id,
    label_of as own_label, official_links, repository_link, rule_for, same_repository,
};

use std::collections::BTreeMap;
#[cfg(windows)]
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::engine::fetch::{
    self, Archive, Cancel, Conduct, Download, FetchError, Progress, Sha256, Sums, Unpinned,
};
use crate::engine::find::same_name;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::hardware::Card;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::list::Reason;
use crate::engine::list::{self, Build, CardMaker, Dropped, Engine, List, Rules, System};
#[cfg(target_os = "linux")]
use crate::engine::mods::{self, Tools};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::setup::{self, SetupError};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::setup::{Files, FilesError};
use crate::engine::state::{DataFolder, Settings};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::update::Updates;
use crate::engine::victory;

pub(crate) use release::{Pace, is_archive};

const TOOLS: &str = "tools";
const INSTALLED: &str = ".installed.json";
const INSTALLED_NEW: &str = ".installed.json.new";
/// The record of an unpacked version that waits for the person to pick its program, beside the
/// installation's record in the build's folder.
const PENDING: &str = ".pending.json";
const PENDING_NEW: &str = ".pending.json.new";
const CLAIM: &str = ".builds.lock";
/// Below the tools.
#[cfg(any(target_os = "linux", windows))]
const PREPARED: &str = ".setup/makers";
/// The digits of a source key in a folder name: sixteen on Windows, so that a path below
/// `%LOCALAPPDATA%` stays below its 260 characters; all sixty-four elsewhere.
#[cfg(windows)]
pub(crate) const KEY_DIGITS: usize = 16;
#[cfg(not(windows))]
pub(crate) const KEY_DIGITS: usize = 64;
/// The name the larp of a person's repository has: in errors, in Storage and in saves.
pub(crate) const LARP: &str = "larp";
/// The program larp's own release starts.
const LARP_EXECUTABLE: &str = "bin/larp.exe";

/// The host, owner and repository of a repository address, without its `https://`: what a row
/// or a backup line names the larp of a person's repository by.
pub(crate) fn repository_name(repository: &str) -> &str {
    repository.strip_prefix("https://").unwrap_or(repository)
}

/// The system this launcher runs on.
#[cfg(target_os = "linux")]
pub const THIS_SYSTEM: System = System::Linux;
#[cfg(target_os = "windows")]
pub const THIS_SYSTEM: System = System::Windows;
#[cfg(target_os = "macos")]
pub const THIS_SYSTEM: System = System::MacOs;

/// The signed fields that identify which code the person agreed to install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    id: String,
    pub(crate) repository: String,
    executable: String,
    tag_prefix: Option<String>,
    archive_name: Option<String>,
    archive_parts: Option<u16>,
    /// Absent where the list names none, so that an older build keeps its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag_suffix: Option<String>,
    /// The engine's name, absent for larp as above. One only a newer launcher knows is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine: Option<String>,
    /// Fields a newer launcher wrote. The settings keep them, and such a source equals none that
    /// this launcher reads from the list, so it proves nothing here.
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl Source {
    /// Display text, list order, eligibility and the release version do not select a source. An
    /// own build's source is its repository's canonical larp source, whatever archive or program
    /// was chosen.
    pub fn of(build: &Build) -> Self {
        if own::is_own_id(&build.id) {
            return own_source(&build.repository);
        }
        Self {
            id: build.id.clone(),
            repository: build.repository.clone(),
            executable: build.executable.clone(),
            tag_prefix: build.tag_prefix.clone(),
            archive_name: build.archive_name.clone(),
            archive_parts: build.archive_parts,
            tag_suffix: build.tag_suffix.clone(),
            engine: (build.engine != Engine::Larp).then(|| build.engine.name().to_owned()),
            unknown: Map::new(),
        }
    }

    /// The engine the source names; `None` for one only a newer launcher knows.
    fn engine(&self) -> Option<Engine> {
        self.engine
            .as_deref()
            .map_or(Some(Engine::Larp), Engine::named)
    }

    /// A fixed-length, case-independent folder key. The record also holds the fields themselves.
    pub fn key(&self) -> Sha256 {
        let bytes = serde_json::to_vec(self).expect("a source holds only strings and a count");
        let mut sum = [0; 32];
        sum.copy_from_slice(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &bytes).as_ref());
        sum.into()
    }

    /// The build these fields describe, as far as they tell one: `None` when a newer launcher
    /// wrote fields into the source that this one does not read.
    fn build(&self) -> Option<Build> {
        if !self.unknown.is_empty() {
            return None;
        }
        let engine = self.engine()?;
        Some(Build {
            id: self.id.clone(),
            name: self.id.clone(),
            line: String::new(),
            repository: self.repository.clone(),
            executable: self.executable.clone(),
            tag_prefix: self.tag_prefix.clone(),
            tag_suffix: self.tag_suffix.clone(),
            other_suffixes: Vec::new(),
            archive_name: self.archive_name.clone(),
            archive_parts: self.archive_parts,
            systems: vec![THIS_SYSTEM],
            makers: Vec::new(),
            not_makers: Vec::new(),
            rules: Rules::default(),
            direct3d: None,
            engine,
        })
    }
}

/// The canonical source of an own build: exactly what `larp_build(link)` gave the link of 0.1.0,
/// whatever archive or program is chosen, so folder, record, saves and shader cache keep their
/// keys.
pub(crate) fn own_source(repository: &str) -> Source {
    Source {
        id: LARP.to_owned(),
        repository: repository.to_owned(),
        executable: LARP_EXECUTABLE.to_owned(),
        tag_prefix: None,
        archive_name: None,
        archive_parts: None,
        tag_suffix: None,
        engine: None,
        unknown: Map::new(),
    }
}

/// One `list::Build` made on the spot for the repository link the person typed: its own build id,
/// name and line, larp's program (`bin/larp.exe`) by default and larp's file rule.
///
/// # Errors
///
/// [`LookupError::Repository`] when `link` is not a repository link.
pub fn larp_build(link: &str) -> Result<Build, LookupError> {
    own::repository_link(link)
        .and_then(|repository| own::build_of(&repository, None))
        .ok_or_else(|| {
            let repository = list::excerpt(link);
            LookupError::Repository {
                detail: format!(
                    "{repository} is not a public repository address like https://host/owner/name"
                ),
                repository,
            }
        })
}

/// The id the saves layer, the shader cache and the played record know an own build by: `larp-`
/// and 32 hexadecimal digits of its source key, so two repositories never share one and none is
/// the official larp's `None`. Half the key's hex digits keep every folder name short.
pub(crate) fn repository_larp_id(source: Sha256) -> String {
    let key = source.to_string();
    format!("larp-{}", &key[..32])
}

/// Whether `installed` is an own build: its own id, or a record of the link of 0.1.0 that larp's
/// own program names.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn is_repository_larp(installed: &Installed) -> bool {
    own::is_own_id(&installed.id)
        || (installed.id == LARP && installed.executable == Path::new(LARP_EXECUTABLE))
}

/// Whether `build` is an own build: its own id, or the bare larp build `larp_build` gives.
pub(crate) fn is_repository_larp_build(build: &Build) -> bool {
    own::is_own_id(&build.id) || (build.id == LARP && build.executable == LARP_EXECUTABLE)
}

/// The id the saves layer and the shader cache know `installed` by: a build of the signed list
/// keeps its id, and an own build its own from its source.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn installed_saves_id(installed: &Installed) -> String {
    if is_repository_larp(installed) {
        return repository_larp_id(installed.source);
    }
    installed.id.clone()
}

/// The id the saves layer and the shader cache know the build a start with these settings uses
/// by: the signed list's chosen build, or the played own build; `None` for the official larp.
pub fn saves_build_id(settings: &Settings, _data_folder: &Path) -> Option<String> {
    settings.build.clone()
}

/// Whether the person said yes to the own build of `repository`, after the warning.
pub fn own_confirmed(settings: &Settings, repository: &str) -> bool {
    settings
        .own_builds
        .find_repository(repository)
        .is_some_and(|entry| entry.confirmed)
}

/// Whether the person said yes to the own build `id`.
pub fn own_confirmed_id(settings: &Settings, id: &str) -> bool {
    settings
        .own_builds
        .find_id(id)
        .is_some_and(|entry| entry.confirmed)
}

/// The repository of the own build `id` as any entry of the settings names it, read or not.
pub fn own_repository_for(settings: &Settings, id: &str) -> Option<String> {
    settings.own_builds.repository_for_id(id)
}

/// Which cards the list keeps a build for, where the computer's is none of them.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OtherCards {
    /// Only cards of these makers get the build.
    Of(Vec<CardMaker>),
    /// Every card but those of this maker, which made the computer's, gets the build.
    NotOf(CardMaker),
}

/// Whether the list in use offers a build for this computer, and when it does not, what keeps
/// the build from it.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fit {
    /// The list offers it for this system and the card the last check found.
    Fits,
    /// Made for other systems, in the entry's order; `cards` is what of the card rules it also
    /// misses, when it does.
    OtherSystems {
        systems: Vec<System>,
        cards: Option<OtherCards>,
    },
    /// Made for this system and other cards than the computer's.
    OtherCards(OtherCards),
}

#[cfg(any(target_os = "linux", windows))]
impl Fit {
    /// Whether the list offers the build for this computer.
    pub fn fits(&self) -> bool {
        matches!(self, Self::Fits)
    }
}

/// How a build of the signed list stands for this computer.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// The list offers it for this system and the card the last check found.
    Fits,
    /// It does not fit, and the person has not agreed to try this source.
    MayTry(Fit),
    /// It does not fit, and the person agreed to try exactly this source after the question.
    Tried(Fit),
}

#[cfg(any(target_os = "linux", windows))]
impl Standing {
    /// The list offers the build for this computer.
    pub fn fits(&self) -> bool {
        matches!(self, Self::Fits)
    }

    /// Whether the person may use the build: the list offers it here, or the person agreed to try
    /// exactly this source.
    pub fn may_use(&self) -> bool {
        !matches!(self, Self::MayTry(_))
    }
}

/// Whether `build` fits for this system and the card the last check found, and when it does not,
/// what keeps it from this computer.
#[cfg(any(target_os = "linux", windows))]
fn fit(build: &Build, card: Option<&Card>) -> Fit {
    let maker = card.and_then(CardMaker::of);
    if !build.systems.contains(&THIS_SYSTEM) {
        return Fit::OtherSystems {
            systems: build.systems.clone(),
            cards: card_rules(build, maker),
        };
    }
    match card_rules(build, maker) {
        Some(cards) => Fit::OtherCards(cards),
        None => Fit::Fits,
    }
}

/// What of `build`'s card rules a computer whose card's maker is `maker` does not meet.
#[cfg(any(target_os = "linux", windows))]
fn card_rules(build: &Build, maker: Option<CardMaker>) -> Option<OtherCards> {
    if build.is_for_card(maker) {
        return None;
    }
    Some(match maker {
        Some(maker) if build.not_makers.contains(&maker) => OtherCards::NotOf(maker),
        _ => OtherCards::Of(build.makers.clone()),
    })
}

/// How `build` stands for this system and the card the last check found, with the person's
/// answers in `settings`: it fits, may be tried after one question, or was tried for exactly
/// this source. The window, `--play`, `print-start`, Storage and Saves all ask this.
#[cfg(any(target_os = "linux", windows))]
pub fn standing(build: &Build, card: Option<&Card>, settings: &Settings) -> Standing {
    answered(fit(build, card), build, settings)
}

/// How a build shows before the first system check has ended, when no card is known yet: only a
/// build made for another system does not fit, by its systems alone.
#[cfg(any(target_os = "linux", windows))]
pub fn standing_until_check(build: &Build, settings: &Settings) -> Standing {
    let fit = if build.systems.contains(&THIS_SYSTEM) {
        Fit::Fits
    } else {
        Fit::OtherSystems {
            systems: build.systems.clone(),
            cards: None,
        }
    };
    answered(fit, build, settings)
}

/// `fit` with whether the person agreed to try exactly `build`'s source.
#[cfg(any(target_os = "linux", windows))]
fn answered(fit: Fit, build: &Build, settings: &Settings) -> Standing {
    if fit.fits() {
        return Standing::Fits;
    }
    if settings.tried_sources.get(&build.id) == Some(&Source::of(build)) {
        Standing::Tried(fit)
    } else {
        Standing::MayTry(fit)
    }
}

/// Why the build the settings chose cannot start here.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChoiceError {
    /// The list in use does not offer the build for this system, or the person has not
    /// confirmed the source it names, or it is not installed.
    NotInstalled { id: String, name: Option<String> },
    /// The build's record cannot be read because another program keeps it open.
    #[cfg(windows)]
    InUse { path: PathBuf },
    /// A file the installed version's record names is missing or of another size, so the start
    /// needs a fresh install.
    Incomplete { name: String },
    /// The own build has not been confirmed by the person after the warning.
    NotConfirmed { name: String },
    /// The list keeps the build for other systems.
    NotForSystem { name: String, systems: Vec<System> },
    /// The list keeps the build for other graphics cards.
    NotForCard { name: String, cards: OtherCards },
    /// The list calls the build, or its installed version, malware.
    Blocked { name: String, text: String },
    /// The list calls the installed version broken, and the person has not agreed to play it.
    Broken { name: String, text: String },
}

/// What `list` says against `build` at `version`: its strictest entry, or the default one for a
/// build of a list that `list` neither names nor drops. Without a version, for one that is not
/// known, only an entry for every version counts. A start, the cards, installs and updates all ask
/// this.
pub fn dropped(list: &List, build: &Build, version: Option<&str>) -> Option<Dropped> {
    let own = is_repository_larp_build(build);
    let id = if own {
        repository_larp_id(Source::of(build).key())
    } else {
        build.id.clone()
    };
    let entry = list.dropped_build(&id, Some(&build.repository), version);
    entry.cloned().or_else(|| {
        let gone = !own && !list.builds.iter().any(|listed| listed.id == build.id);
        gone.then(|| Dropped::unnamed(build))
    })
}

/// Whether the person agreed to play this version of the build `id` although the list calls it
/// broken.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn plays_broken(settings: &Settings, id: &str, version: &str) -> bool {
    let agreed = settings.broken_builds.get(id);
    agreed.is_some_and(|versions| versions.contains(version))
}

/// The installed version of the build `settings.build` names: a build of the signed list that the
/// list in use names for this computer, or that the person agreed to try, with its source
/// confirmed; one the list no longer names, from its own record; or an own build of a read entry,
/// confirmed, with its files whole and its program known. Nothing the list calls malware, and
/// nothing it calls broken before the person agreed to that version. The one function the window,
/// `--play`, `print-start` and `bench` ask which build a start uses.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn chosen(
    updates: &Updates,
    data_folder: &Path,
    card: Option<&Card>,
    settings: &Settings,
) -> Result<Option<Installed>, ChoiceError> {
    let Some(id) = settings.build.as_deref() else {
        return Ok(None);
    };
    let is_own = own::is_own_id(id);
    let listed = updates.with_lists(|lists| {
        let mut builds = lists.current().builds.iter();
        builds.find(|build| build.id == id).cloned()
    });
    let is_listed = listed.is_some();
    let own = settings.own_builds.find_id(id);
    let mut found = None;
    let build = if is_own {
        own.and_then(OwnBuild::build)
    } else {
        listed.clone().or_else(|| {
            let left = recorded(data_folder, id, settings)?;
            found = Some(left.installed);
            Some(left.build)
        })
    };
    let Some(build) = build else {
        // An own build whose entry cannot be read still has its repository there.
        let repository = settings.own_builds.repository_for_id(id);
        let name = repository.as_deref().map(own::label_of);
        let entry = updates.with_lists(|lists| {
            let list = lists.current();
            list.dropped_build(id, repository.as_deref(), None).cloned()
        });
        let id = id.to_owned();
        return Err(match entry {
            Some(entry) if entry.reason == Reason::Malware => ChoiceError::Blocked {
                name: name.unwrap_or(id),
                text: entry.text,
            },
            Some(_) | None => ChoiceError::NotInstalled { id, name },
        });
    };
    let name = if is_own {
        own::label_of(&build.repository)
    } else {
        build.name.clone()
    };
    let state = match found {
        Some(installed) => Ok(Some(installed)),
        None => installed_state(data_folder, &build),
    };
    let version = match &state {
        Ok(Some(installed)) => Some(installed.version.as_str()),
        Ok(None) | Err(_) => None,
    };
    let entry = updates.with_lists(|lists| dropped(lists.current(), &build, version));
    // Before every other refusal, whose advice would be to install it again or to try it.
    if let Some(entry) = &entry
        && entry.reason == Reason::Malware
    {
        return Err(ChoiceError::Blocked {
            name,
            text: entry.text.clone(),
        });
    }
    let mut installed = match own {
        Some(own) => own_chosen(state, own)?,
        None => listed_chosen(state, &build, is_listed, entry.is_some(), card, settings)?,
    };
    if let Some(listed) = &listed {
        installed.rules.clone_from(&listed.rules);
        #[cfg(windows)]
        installed.direct3d.clone_from(&listed.direct3d);
    }
    match entry {
        Some(entry)
            if entry.reason == Reason::Broken
                && !plays_broken(settings, id, &installed.version) =>
        {
            Err(ChoiceError::Broken {
                name,
                text: entry.text,
            })
        }
        Some(_) | None => Ok(Some(installed)),
    }
}

/// The build `id` as its installation's record names it, for one no list names any more: of
/// several sources the one the person confirmed last.
#[cfg(any(target_os = "linux", windows))]
fn recorded(data_folder: &Path, id: &str, settings: &Settings) -> Option<Unlisted> {
    let confirmed = settings.warned_sources.get(id);
    let wanted = |build: &Build| build.id == id && !is_repository_larp_build(build);
    installations(data_folder, wanted)
        .into_iter()
        .min_by_key(|left| confirmed != Some(&Source::of(&left.build)))
}

/// The name and the rules of the build `settings` names: its list entry while the list names it,
/// else its installed record; `None` for the official larp and an own build.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn chosen_rules(
    updates: Option<&Updates>,
    data_folder: &Path,
    settings: &Settings,
) -> Option<(String, Rules)> {
    let id = settings.build.as_deref()?;
    if own::is_own_id(id) {
        return None;
    }
    if let Some(found) = updates.and_then(|updates| {
        updates.with_lists(|lists| {
            lists
                .current()
                .builds
                .iter()
                .find(|build| build.id == id)
                .map(|build| (build.name.clone(), build.rules.clone()))
        })
    }) {
        return Some(found);
    }
    let left = recorded(data_folder, id, settings)?;
    Some((left.build.name, left.installed.rules))
}

/// Writes the chosen build's rows, swaps and Direct3D version into its record where they differ.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn keep_rules(data_folder: &Path, build: &Installed) -> Result<(), InstallError> {
    let folder = data_folder
        .join(TOOLS)
        .join(format!("maker-{}", folder_key(build.source)));
    let Some(mut record) =
        Record::read_any(&folder).filter(|record| record.source.key() == build.source)
    else {
        return Ok(());
    };
    if record.unread == build.rules.unread
        && record.swaps == build.rules.swaps
        && record.direct3d == build.direct3d
    {
        return Ok(());
    }
    record.unread.clone_from(&build.rules.unread);
    record.swaps.clone_from(&build.rules.swaps);
    record.direct3d.clone_from(&build.direct3d);
    write_record(&folder, &record, &Cancel::default())
}

/// The installed version of a build of a list, whose place on the disk says `state`. One that is
/// `dropped` is not asked whether it fits here: the person has it from when the list offered it.
/// One no longer `listed` has no source to compare the person's yes with.
#[cfg(any(target_os = "linux", windows))]
fn listed_chosen(
    state: Result<Option<Installed>, UnreadableInstalled>,
    build: &Build,
    listed: bool,
    dropped: bool,
    card: Option<&Card>,
    settings: &Settings,
) -> Result<Installed, ChoiceError> {
    let not_installed = |name: Option<&String>| ChoiceError::NotInstalled {
        id: build.id.clone(),
        name: name.cloned(),
    };
    if !dropped {
        match standing(build, card, settings) {
            Standing::MayTry(Fit::OtherSystems { systems, .. }) => {
                return Err(ChoiceError::NotForSystem {
                    name: build.name.clone(),
                    systems,
                });
            }
            Standing::MayTry(Fit::OtherCards(cards)) => {
                return Err(ChoiceError::NotForCard {
                    name: build.name.clone(),
                    cards,
                });
            }
            Standing::Fits | Standing::Tried(_) | Standing::MayTry(Fit::Fits) => {}
        }
    }
    if listed && settings.warned_sources.get(&build.id) != Some(&Source::of(build)) {
        return Err(not_installed(Some(&build.name)));
    }
    match state {
        // Nothing can repair a dropped one.
        Ok(Some(installed)) if installed.damaged && dropped => Err(not_installed(None)),
        Ok(Some(installed)) if installed.damaged => Err(ChoiceError::Incomplete {
            name: build.name.clone(),
        }),
        Ok(Some(installed)) => Ok(installed),
        Ok(None) | Err(UnreadableInstalled::Unreadable) => Err(not_installed(Some(&build.name))),
        #[cfg(windows)]
        Err(UnreadableInstalled::InUse { path }) => Err(ChoiceError::InUse { path }),
    }
}

/// The installed version of the played own build of `entry`, whose place on the disk says `state`,
/// when the person said yes to it, its files are whole and its program is known.
#[cfg(any(target_os = "linux", windows))]
fn own_chosen(
    state: Result<Option<Installed>, UnreadableInstalled>,
    entry: &OwnBuild,
) -> Result<Installed, ChoiceError> {
    let name = entry.label();
    if !entry.confirmed {
        return Err(ChoiceError::NotConfirmed { name });
    }
    match state {
        Ok(Some(installed)) if installed.damaged && entry.program.is_some() => {
            Err(ChoiceError::Incomplete { name })
        }
        Ok(Some(installed)) if entry.program.is_some() => Ok(installed),
        Ok(_) | Err(UnreadableInstalled::Unreadable) => Err(ChoiceError::NotInstalled {
            id: entry.id(),
            name: Some(name),
        }),
        #[cfg(windows)]
        Err(UnreadableInstalled::InUse { path }) => Err(ChoiceError::InUse { path }),
    }
}

/// The digits a source's key takes in folder names: sixteen on Windows, all sixty-four elsewhere.
pub(crate) fn folder_key(key: Sha256) -> String {
    let mut digits = key.to_string();
    digits.truncate(KEY_DIGITS);
    digits
}

/// Whether `digits` can be a source's key as [`folder_key`] writes it on this system.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn is_folder_key(digits: &str) -> bool {
    digits.len() == KEY_DIGITS && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// What the API said about an asset beyond the download itself: the same tag coming back with
/// other bytes shows here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mark {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
    size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    updated: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created: Option<String>,
    /// The marks of a numbered set's parts, so a part replaced under the same tag and total
    /// size is another mark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parts: Option<Vec<Self>>,
}

impl Mark {
    /// The SHA-256 the API announced as `sha256:<hex>`, where it names one the launcher reads.
    fn digest_sha256(&self) -> Option<Sha256> {
        let hex = self.digest.as_deref()?.strip_prefix("sha256:")?;
        hex.parse().ok()
    }
}

/// A release a lookup found, with what the API said about its chosen file.
#[derive(Debug, Clone)]
struct Found {
    release: Release,
}

/// A build's newest release, as its repository names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Its tag, which names the version's folder.
    pub version: String,
    /// Whole seconds since 1970, then decimal digits without trailing zeroes.
    pub published: u64,
    pub fraction: String,
    /// The name of its one archive.
    pub asset: String,
    /// The archive's size in bytes, as the release names it.
    pub size: u64,
    pub(crate) source: Sha256,
    pub(crate) download: Download,
    pub(crate) sums: Option<Sums>,
    pub(crate) archive: Archive,
}

/// The installed version of a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The source key also separates the prepared links of otherwise identical versions.
    pub source: Sha256,
    /// Identifies the downloaded bytes, not a signed checksum.
    pub sha256: Sha256,
    pub id: String,
    pub version: String,
    /// Whole seconds since 1970, then decimal digits without trailing zeroes.
    pub published: u64,
    pub fraction: String,
    /// The folder of the release that holds the executable: its files, or their one folder.
    pub root: PathBuf,
    /// The executable's path below `root`, as the list names it.
    pub executable: PathBuf,
    /// A file the version record names is missing or has another size than the record says, so a
    /// start refuses it until a fresh install repairs it. It stays an installed build for Storage
    /// and the Builds page meanwhile.
    pub damaged: bool,
    /// The rows the build does not take from larp's files and what it gets for a value it
    /// refuses, as the list names it or as its record keeps them.
    pub rules: Rules,
    /// The version of Microsoft's Direct3D 12 runtime the build asks for.
    pub direct3d: Option<String>,
    pub engine: Engine,
}

#[cfg(any(target_os = "linux", windows))]
impl Installed {
    pub(crate) fn is_victorys(&self) -> bool {
        self.engine == Engine::Victory
    }
}

/// What a build's card offers to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    /// The download's size in bytes.
    pub size: u64,
    /// The maker replaced the file under the installed tag: the same version with other bytes.
    pub changed: bool,
}

/// The newest release each build's lookup found, by the build's id.
#[derive(Debug, Clone, Default)]
pub struct Newest(BTreeMap<String, Found>);

impl Newest {
    pub fn get(&self, id: &str) -> Option<&Release> {
        self.0.get(id).map(|found| &found.release)
    }

    /// Asks the build's repository for its newest release that is no test release, and keeps it.
    /// An unavailable repository leaves the last offer alone. A refused release withdraws it.
    ///
    /// Blocks until the repository answered, so it belongs on a thread of its own, outside any
    /// async runtime.
    pub fn look_up(&mut self, build: &Build, cancel: &Cancel) -> Result<&Release, LookupError> {
        self.look_up_with(&Pace::RELEASED, build, cancel)
    }

    pub(crate) fn look_up_with(
        &mut self,
        pace: &Pace,
        build: &Build,
        cancel: &Cancel,
    ) -> Result<&Release, LookupError> {
        let found = release::newest(pace, build, cancel).inspect_err(|error| {
            if error.withdraws_offer()
                || self
                    .get(&build.id)
                    .is_some_and(|old| old.source != Source::of(build).key())
            {
                self.0.remove(&build.id);
            }
        })?;
        let kept = self.0.entry(build.id.clone()).insert_entry(found);
        Ok(&kept.into_mut().release)
    }
}

impl LookupError {
    pub(crate) fn withdraws_offer(&self) -> bool {
        matches!(
            self,
            Self::NoArchive { .. }
                | Self::SeveralArchives { .. }
                | Self::BadVersion { .. }
                | Self::Unreadable { refused: true, .. }
                | Self::NoRelease { .. }
                | Self::Repository { .. }
        )
    }
}

/// What the build's card offers: the release when it is newer than the installed version, when no
/// version is installed, or when the installed version is damaged so a fresh install repairs it.
pub fn offer(release: &Release, installed: Option<&Installed>) -> Option<Offer> {
    let newer = installed.is_none_or(|installed| {
        installed.damaged
            || installed.source != release.source
            || (installed.version != release.version
                && (release.published, &release.fraction)
                    > (installed.published, &installed.fraction))
    });
    newer.then(|| Offer {
        version: release.version.clone(),
        size: release.size,
        changed: false,
    })
}

/// Asks the repository of the own build `build` for its newest release and chooses its archive
/// under `rule` for `system` and a card of `maker`, without downloading it: the archive the rule
/// took, or the rows for the person to pick from.
///
/// Blocks until the repository answered, so it belongs on a thread of its own, outside any async
/// runtime.
///
/// # Errors
///
/// [`LookupError`] when the repository cannot be asked, names no stable release, names no archive
/// the launcher takes or names an archive at an address it does not take.
pub fn own_lookup(
    build: &Build,
    rule: Option<&FileRule>,
    system: System,
    maker: Option<CardMaker>,
    cancel: &Cancel,
) -> Result<OwnLookup, LookupError> {
    own_lookup_with(&Pace::RELEASED, build, rule, system, maker, cancel)
}

pub(crate) fn own_lookup_with(
    pace: &Pace,
    build: &Build,
    rule: Option<&FileRule>,
    system: System,
    maker: Option<CardMaker>,
    cancel: &Cancel,
) -> Result<OwnLookup, LookupError> {
    release::newest_own(pace, build, rule, system, maker, cancel)
}

/// What an own build's card offers: a release not installed yet, a damaged installation to repair,
/// a newer release, or the installed tag carrying other bytes than the installation's record
/// names.
pub fn own_offer(
    data_folder: &Path,
    build: &Build,
    choice: &OwnChoice,
    installed: Option<&Installed>,
) -> Option<Offer> {
    let release = &choice.release;
    let offer = |changed: bool| {
        Some(Offer {
            version: release.version.clone(),
            size: release.size,
            changed,
        })
    };
    if let Some((_, pending)) = pending_checked(data_folder, build) {
        let newer = release.version != pending.version
            && (release.published, &release.fraction) > (pending.published, &pending.fraction);
        if !newer {
            // The release waiting for its program pick is not downloaded again.
            return None;
        }
    }
    let Some(installed) = installed else {
        return offer(false);
    };
    if installed.damaged || installed.source != release.source {
        return offer(false);
    }
    if installed.version != release.version {
        let newer =
            (release.published, &release.fraction) > (installed.published, &installed.fraction);
        return newer.then(|| Offer {
            version: release.version.clone(),
            size: release.size,
            changed: false,
        });
    }
    let changed = installed_record(data_folder, build)
        .ok()
        .flatten()
        .is_some_and(|(_, record)| record.mark.as_ref().is_some_and(|old| *old != choice.mark));
    changed.then(|| Offer {
        version: release.version.clone(),
        size: release.size,
        changed: true,
    })
}

/// The build's installed version, when one is complete in the data folder and holds the executable
/// the list names for it. A version whose record-named files are missing or changed is still
/// installed here, with [`Installed::damaged`] set, so Storage and the Builds page keep it until a
/// fresh install repairs it. Asks no network and changes nothing.
pub fn installed(data_folder: &Path, build: &Build) -> Option<Installed> {
    installed_state(data_folder, build).ok().flatten()
}

/// `.installed.json` is there and cannot be read as a record of this source, so which version is
/// installed cannot be told.
#[derive(Debug)]
pub(crate) enum UnreadableInstalled {
    /// Another program keeps the record open past the wait.
    #[cfg(windows)]
    InUse { path: PathBuf },
    /// The record is there and cannot be read.
    Unreadable,
}

/// The build's installed version, keeping apart a maker folder whose `.installed.json` is there
/// and cannot be read (`Err`) from one with no version installed (`Ok(None)`). A damaged
/// installation is still installed here. Asks no network and changes nothing.
pub(crate) fn installed_state(
    data_folder: &Path,
    build: &Build,
) -> Result<Option<Installed>, UnreadableInstalled> {
    match installed_found(data_folder, build)? {
        InstalledFound::Ready(installed, _record) | InstalledFound::Broken(installed, _record) => {
            Ok(Some(*installed))
        }
        InstalledFound::Absent => Ok(None),
    }
}

/// As [`installed_state`], with the record that names the version. A damaged installation gives
/// `None`, as no version the record names is whole.
fn installed_record(
    data_folder: &Path,
    build: &Build,
) -> Result<Option<(Installed, Record)>, UnreadableInstalled> {
    match installed_found(data_folder, build)? {
        InstalledFound::Ready(installed, record) => Ok(Some((*installed, *record))),
        InstalledFound::Absent | InstalledFound::Broken(_, _) => Ok(None),
    }
}

/// What the maker folder holds of the version in use.
enum InstalledFound {
    Ready(Box<Installed>, Box<Record>),
    Absent,
    /// The record and its files folder are there, and a file the record names is gone or, as a
    /// program file, of another size.
    Broken(Box<Installed>, Box<Record>),
}

fn installed_found(
    data_folder: &Path,
    build: &Build,
) -> Result<InstalledFound, UnreadableInstalled> {
    let source = Source::of(build);
    let key = source.key();
    let Ok(name) = folder_name(build, key) else {
        return Ok(InstalledFound::Absent);
    };
    let folder = data_folder.join(TOOLS).join(name);
    let record = match Record::state(&folder, &source) {
        Ok(RecordState::Read(record)) => *record,
        Ok(RecordState::Unreadable) => return Err(UnreadableInstalled::Unreadable),
        #[cfg(windows)]
        Err(InstallError::InUse { path }) => return Err(UnreadableInstalled::InUse { path }),
        Err(InstallError::File { .. } | InstallError::DiskFull { .. }) => {
            return Err(UnreadableInstalled::Unreadable);
        }
        Ok(RecordState::Absent) | Err(_) => return Ok(InstalledFound::Absent),
    };
    let slot = folder.join(record.slot());
    let Some(files) = fetch::complete_files(&slot, record.sha256) else {
        return Ok(InstalledFound::Absent);
    };
    let executable = if own::is_own_id(&build.id) {
        record
            .program
            .as_deref()
            .map_or_else(|| PathBuf::from(&build.executable), PathBuf::from)
    } else {
        PathBuf::from(&build.executable)
    };
    let root = release_root(&files, &executable).ok();
    if !fetch::fits_record(&slot) {
        let root = root.unwrap_or_else(|| files.clone());
        let mut installed = record.installed(&build.id, key, root, executable);
        installed.damaged = true;
        return Ok(InstalledFound::Broken(
            Box::new(installed),
            Box::new(record),
        ));
    }
    let Some(root) = root else {
        return Ok(InstalledFound::Absent);
    };
    let installed = record.installed(&build.id, key, root, executable);
    Ok(InstalledFound::Ready(Box::new(installed), Box::new(record)))
}

/// The own build a start uses: the played own build when `settings.build` names one, with the
/// version installed for it. `None` when the official larp starts or a build of the signed list
/// is the one chosen.
pub fn larp_in_use(settings: &Settings, data_folder: &Path) -> Option<(Build, Installed)> {
    let id = settings.build.as_deref()?;
    if !own::is_own_id(id) {
        return None;
    }
    let entry = settings.own_builds.find_id(id)?;
    let build = entry.build()?;
    let installed = installed(data_folder, &build)?;
    Some((build, installed))
}

/// An installation under the tools tree that the builds given do not name: the build its record
/// names and the version in use there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unlisted {
    pub build: Build,
    pub installed: Installed,
}

/// The installations under `data_folder`'s tools tree whose source keys are none of `known`, each
/// with the build its record names, sorted by their folder name. Reads, and changes nothing.
pub fn unlisted(data_folder: &Path, known: &[Sha256]) -> Vec<Unlisted> {
    let wanted = |build: &Build| !known.contains(&Source::of(build).key());
    installations(data_folder, wanted)
}

/// The installations of the `wanted` builds, by their records. The files of no other are looked at:
/// every screen asks for the chosen build alone once it left the list.
fn installations(data_folder: &Path, wanted: impl Fn(&Build) -> bool) -> Vec<Unlisted> {
    let tools = data_folder.join(TOOLS);
    let Ok(entries) = fs::read_dir(&tools) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            name.strip_prefix("maker-")?;
            Some(name)
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|name| {
            let record = Record::read_any(&tools.join(&name))?;
            let key = record.source.key();
            let mut build = record.source.build()?;
            if let Some(name) = record.name.as_deref().filter(|name| sound_build_name(name)) {
                build.name.clear();
                build.name.push_str(name);
            }
            let folder = folder_name(&build, key).ok()?;
            if !wanted(&build) || folder != name {
                return None;
            }
            let installed = installed(data_folder, &build)?;
            Some(Unlisted { build, installed })
        })
        .collect()
}

/// A build's name a record may hold: not empty, at most 64 characters, with no control
/// character.
fn sound_build_name(name: &str) -> bool {
    let length = name.chars().count();
    (1..=64).contains(&length) && !name.trim().is_empty() && !name.chars().any(char::is_control)
}

/// The name `installed` was installed under, from its record; `None` in one an older launcher
/// wrote.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn installed_name(installed: &Installed) -> Option<String> {
    let maker = format!("maker-{}", folder_key(installed.source));
    let mut folders = installed.root.ancestors();
    let folder = folders.find(|folder| folder.file_name() == Some(OsStr::new(&maker)))?;
    let name = Record::read_any(folder)?.name?;
    sound_build_name(&name).then_some(name)
}

/// The repository the record of `installed` names, when it is the larp of a person's repository:
/// Storage's row names it so that it is never taken for the official larp's.
#[cfg(target_os = "linux")]
pub(crate) fn repository_of(data_folder: &Path, installed: &Installed) -> Option<String> {
    if !is_repository_larp(installed) {
        return None;
    }
    let folder = data_folder
        .join(TOOLS)
        .join(format!("maker-{}", folder_key(installed.source)));
    Record::read_any(&folder).map(|record| record.source.repository)
}

/// Whether `folder` has a record of an installed version, readable or not: a folder whose record
/// cannot be read stays whole in Storage.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn has_record(folder: &Path) -> bool {
    fs::symlink_metadata(folder.join(INSTALLED)).is_ok()
}

/// Why the files of a start cannot be chosen.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StartError {
    /// The signed list, or the build the person chose from it or added, cannot give the start its
    /// files.
    #[error(transparent)]
    Files(#[from] FilesError),
}

/// The files of the next start: the signed list's for `card`, with the build the person chose
/// from it or added to the list, in larp's place. Reads the disk only: downloads nothing and asks
/// no host.
///
/// `--play`, `print-start`, the window's Play, `bench` and the storage pages all ask this one
/// function which build a start uses; it asks [`chosen`].
///
/// # Errors
///
/// [`StartError::Files`] when the list names nothing a start needs or the chosen build cannot
/// start.
#[cfg(any(target_os = "linux", windows))]
pub fn start_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<Files, StartError> {
    Files::for_start_chosen(updates, card, settings, data_folder).map_err(StartError::Files)
}

/// As [`start_files`] for the version before a yes the person has not started: `None` while no
/// yes waits with a version before it.
#[cfg(any(target_os = "linux", windows))]
pub fn start_files_before(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Option<Result<Files, StartError>> {
    Files::for_start_before(updates, card, settings, data_folder)
        .map(|result| result.map_err(StartError::Files))
}

/// What installing an own build, or picking the program of one that waits, did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "an installed build is returned whole, or the call names the programs to pick from"
)]
pub enum OwnInstall {
    /// The version is installed and in use.
    Installed(Installed),
    /// The unpacked version waits in the build's folder for the person to pick one of these
    /// programs: paths below the release root, in the archive's order.
    ChooseProgram { programs: Vec<String> },
}

/// Installs the own build's release as its version in use, beside larp and every other build. When
/// the release holds several programs and none the entry names, or `bin/larp.exe`, the unpacked
/// version stays in the build's folder with a pending record and [`OwnInstall::ChooseProgram`]
/// names the rows; the version before stays in use until a program is picked.
///
/// Blocks until then, so it belongs on a thread of its own, outside any async runtime; `progress`
/// is called on that thread.
///
/// # Errors
///
/// As [`install`], and [`InstallError::NoProgram`] when the release holds no program for Windows.
pub fn install_own(
    data_folder: &DataFolder,
    build: &Build,
    choice: &OwnChoice,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<OwnInstall, InstallError> {
    refuse_taken(data_folder)?;
    install_own_with(
        &Conduct::RELEASED,
        data_folder.path(),
        build,
        choice,
        cancel,
        progress,
    )
}

pub(crate) fn install_own_with(
    conduct: &Conduct,
    data_folder: &Path,
    build: &Build,
    choice: &OwnChoice,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<OwnInstall, InstallError> {
    match install_inner(
        conduct,
        data_folder,
        build,
        &choice.release,
        Some(&choice.mark),
        cancel,
        progress,
    )? {
        InstallEnd::Installed(installed) => Ok(OwnInstall::Installed(installed)),
        InstallEnd::ChooseProgram { programs } => Ok(OwnInstall::ChooseProgram { programs }),
    }
}

/// Installs the release as the build's version in use, beside larp and every other build, and
/// gives it. The version before stays in use until the new one is complete and holds its
/// executable, and is removed afterwards.
///
/// Blocks until then, so it belongs on a thread of its own, outside any async runtime; `progress`
/// is called on that thread.
pub fn install(
    data_folder: &DataFolder,
    build: &Build,
    release: &Release,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Installed, InstallError> {
    refuse_taken(data_folder)?;
    install_with(
        &Conduct::RELEASED,
        data_folder.path(),
        build,
        release,
        cancel,
        progress,
    )
}

pub(crate) fn install_with(
    conduct: &Conduct,
    data_folder: &Path,
    build: &Build,
    release: &Release,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Installed, InstallError> {
    match install_inner(conduct, data_folder, build, release, None, cancel, progress)? {
        InstallEnd::Installed(installed) => Ok(installed),
        InstallEnd::ChooseProgram { .. } => Err(InstallError::Source {
            id: build.id.clone(),
            detail: "a listed build asked for a program pick".to_owned(),
        }),
    }
}

/// What [`install_inner`] did.
#[expect(
    clippy::large_enum_variant,
    reason = "an installed build is returned whole, or the call names the programs to pick from"
)]
enum InstallEnd {
    Installed(Installed),
    ChooseProgram { programs: Vec<String> },
}

fn install_inner(
    conduct: &Conduct,
    data_folder: &Path,
    build: &Build,
    release: &Release,
    mark: Option<&Mark>,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<InstallEnd, InstallError> {
    let source = Source::of(build);
    let key = source.key();
    let name = folder_name(build, key)?;
    let place = Place::find(data_folder)?;
    let _claim = Claim::acquire(place.path())?;
    if release.source != key {
        return Err(InstallError::Source {
            detail: format!(
                "the release was selected for a different source of {:?}",
                build.id
            ),
            id: build.id.clone(),
        });
    }
    let folder = place.path().join(&name);
    let previous = Record::read(&folder, &source)?;
    let version_folder = version_folder(&folder, &release.version);
    let lock = folder.join(format!(".{version_folder}.lock"));
    // Two tags differing only in case can name the same folder on disk.
    let alternate = previous
        .as_ref()
        .is_some_and(|old| !old.alternate && old.folder().eq_ignore_ascii_case(&version_folder));
    let own = own::is_own_id(&build.id);
    let unpinned = Unpinned {
        name,
        version: version_folder.clone(),
        alternate,
        own_source: is_repository_larp_build(build),
        download: release.download.clone(),
        sums: release.sums.clone(),
        size: release.size,
        archive: release.archive,
    };
    let failed = |source| match source {
        FetchError::Cancelled => InstallError::Cancelled,
        source => InstallError::Fetch {
            id: build.id.clone(),
            version: release.version.clone(),
            source: Box::new(source),
        },
    };
    let (files, sha256) = fetch::fetch_unpinned(conduct, place.path(), &unpinned, cancel, progress)
        .map_err(failed)?;
    // The download can have taken an hour.
    place.check()?;
    let mut record = Record {
        source,
        name: Some(build.name.clone()),
        version: release.version.clone(),
        folder: (version_folder != release.version).then_some(version_folder),
        published: release.published,
        fraction: release.fraction.clone(),
        alternate,
        sha256,
        mark: mark.cloned(),
        program: None,
        file: None,
        unread: build.rules.unread.clone(),
        swaps: build.rules.swaps.clone(),
        direct3d: build.direct3d.clone(),
    };
    let slot = record.slot();
    let candidate = folder.join(&slot);
    // Bytes that do not match the digest the API announced never become the installed file.
    if let Some(expected) = mark.and_then(Mark::digest_sha256)
        && sha256 != expected
    {
        if let Err(_leftover) = fetch::remove_version(&candidate) {}
        return Err(InstallError::Fetch {
            id: build.id.clone(),
            version: release.version.clone(),
            source: Box::new(FetchError::WrongSha256 {
                address: download_address(&release.download),
                expected,
                found: sha256,
            }),
        });
    }
    let mut executable = PathBuf::from(&build.executable);
    if own {
        let programs = own::programs(&candidate, &files, &build.executable);
        match own::choose(&programs, &build.executable) {
            own::Pick::None => {
                if let Err(_leftover) = fetch::remove_version(&candidate) {}
                if previous.is_none() {
                    // A first install that leaves no program leaves nothing of the build on the
                    // disk: the maker folder and the version's lock go too.
                    if let Err(_leftover) = remove_file_raw(&lock) {}
                    if let Err(_leftover) = fs::remove_dir(&folder) {}
                }
                return Err(InstallError::NoProgram {
                    file: release.asset.clone(),
                });
            }
            own::Pick::Ask(programs) => {
                let old_pending = pending_in(&folder);
                let previous_slot = previous.as_ref().map(Record::slot);
                let pending = Pending {
                    source: record.source.clone(),
                    name: record.name.clone(),
                    version: record.version.clone(),
                    folder: record.folder.clone(),
                    published: record.published,
                    fraction: record.fraction.clone(),
                    alternate: record.alternate,
                    sha256: record.sha256,
                    mark: record.mark,
                    file: release.asset.clone(),
                    programs: programs.clone(),
                };
                place.check()?;
                write_pending(&folder, &pending, cancel)?;
                if let Some(old) = old_pending {
                    let old_slot = fetch::build_slot(old.folder(), old.alternate);
                    let in_use = previous_slot
                        .as_deref()
                        .is_some_and(|kept| is_called(OsStr::new(&old_slot), kept));
                    if !is_called(OsStr::new(&old_slot), &slot)
                        && !in_use
                        && let Err(_leftover) = fetch::remove_version(&folder.join(old_slot))
                    {
                    }
                }
                return Ok(InstallEnd::ChooseProgram { programs });
            }
            own::Pick::One(program) => {
                record.program = Some(program.clone());
                record.file = Some(release.asset.clone());
                executable = PathBuf::from(program);
            }
        }
    }
    let root = release_root(&files, &executable).map_err(|missing| {
        if let Err(_leftover) = fetch::remove_version(&candidate) {}
        let (id, version) = (build.id.clone(), release.version.clone());
        let executable = executable.to_string_lossy().into_owned();
        match missing {
            Missing::Nowhere => InstallError::NoExecutable {
                id,
                version,
                executable,
            },
            Missing::Twice => InstallError::TwoExecutables {
                id,
                version,
                executable,
            },
        }
    })?;
    if build.engine == Engine::Victory
        && let Err(source) = victory::check_release(&root, build, &release.version)
    {
        if let Err(_leftover) = fetch::remove_version(&candidate) {}
        return Err(failed(source));
    }
    if let Some(old) = previous
        && old.version == record.version
        && old.sha256 == sha256
        && old.published == record.published
        && old.fraction == record.fraction
        && old.mark == record.mark
        && old.program == record.program
        && old.file == record.file
        && let Some(current) = installed(data_folder, build)
        && fetch::same_build(&folder.join(old.slot()), &candidate, cancel, progress)
            .map_err(failed)?
    {
        place.check()?;
        // As below. The next start then prepares this version anew, with what its folder had lost.
        #[cfg(windows)]
        let is_old_unused = {
            let moved = place.stash_prepared(key)?;
            place.drop_prepared(key, moved)
        };
        #[cfg(not(windows))]
        let is_old_unused = true;
        if is_old_unused {
            clear_others(&folder, &old.slot());
        }
        return Ok(InstallEnd::Installed(current));
    }
    place.check()?;
    // On Windows the prepared folders are moved aside first, this version's too, whose links lead
    // to the files before: a file another program still holds stops the update before the record
    // changes what starts, and a record that cannot be written puts the old folders back.
    #[cfg(windows)]
    let moved_prepared = place.stash_prepared(key)?;
    #[cfg(windows)]
    if let Err(error) = write_record(&folder, &record, cancel) {
        place.restore_prepared(&moved_prepared);
        return Err(error);
    }
    #[cfg(not(windows))]
    write_record(&folder, &record, cancel)?;
    drop(remove_file(&folder.join(PENDING)));
    place.check()?;
    #[cfg(not(windows))]
    if let Err(_leftover) = place.clear_prepared(key, &executable, Some(&record.version)) {}
    // The files of an old version tell what in its prepared folder is SixStar's, so the version
    // stays, until the next install or opening, while something of that folder is still held.
    #[cfg(windows)]
    let is_old_unused = place.drop_prepared(key, moved_prepared);
    #[cfg(not(windows))]
    let is_old_unused = true;
    if is_old_unused {
        clear_others(&folder, &slot);
    }
    // As [`installed`] names it, whatever a link at `tools` leads to.
    let root = match root.strip_prefix(place.path()) {
        Ok(inside) => data_folder.join(TOOLS).join(inside),
        Err(_elsewhere) => root,
    };
    Ok(InstallEnd::Installed(
        record.installed(&build.id, key, root, executable),
    ))
}

/// Completes an own build's install that waits for its program: writes the installation record
/// with `program` (one of the paths of the pending record) and deletes the pending record, with
/// the version before removed once the new one is in use.
///
/// # Errors
///
/// [`InstallError::NoPending`] when no version waits, [`InstallError::Source`] when `program` is
/// not one of the programs found, and the errors of [`install`] for the disk.
pub fn pick_own_program(
    data_folder: &DataFolder,
    build: &Build,
    program: &str,
) -> Result<Installed, InstallError> {
    refuse_taken(data_folder)?;
    pick_own_program_in(data_folder.path(), build, program)
}

pub(crate) fn pick_own_program_in(
    data_folder: &Path,
    build: &Build,
    program: &str,
) -> Result<Installed, InstallError> {
    let source = Source::of(build);
    let key = source.key();
    let name = folder_name(build, key)?;
    let place = Place::find(data_folder)?;
    let _claim = Claim::acquire(place.path())?;
    let folder = place.path().join(&name);
    let pending = pending_record(&folder, &source).ok_or_else(|| InstallError::NoPending {
        id: build.id.clone(),
    })?;
    if !pending.programs.iter().any(|known| known == program) || !list::is_inside(program) {
        return Err(InstallError::Source {
            id: build.id.clone(),
            detail: format!("{program:?} is not one of the programs the release holds"),
        });
    }
    let slot = folder.join(fetch::build_slot(pending.folder(), pending.alternate));
    let files =
        fetch::complete_files(&slot, pending.sha256).ok_or_else(|| InstallError::Source {
            id: build.id.clone(),
            detail: "the release that waited for its program is no longer whole".to_owned(),
        })?;
    let executable = PathBuf::from(program);
    let root = release_root(&files, &executable).map_err(|missing| match missing {
        Missing::Nowhere => InstallError::NoExecutable {
            id: build.id.clone(),
            version: pending.version.clone(),
            executable: program.to_owned(),
        },
        Missing::Twice => InstallError::TwoExecutables {
            id: build.id.clone(),
            version: pending.version.clone(),
            executable: program.to_owned(),
        },
    })?;
    let record = Record {
        source: pending.source,
        name: pending.name,
        version: pending.version,
        folder: pending.folder,
        published: pending.published,
        fraction: pending.fraction,
        alternate: pending.alternate,
        sha256: pending.sha256,
        mark: pending.mark,
        program: Some(program.to_owned()),
        file: Some(pending.file),
        unread: Vec::new(),
        swaps: BTreeMap::new(),
        direct3d: None,
    };
    let slot = record.slot();
    place.check()?;
    // On Windows the prepared folders are moved aside first, as in an install.
    #[cfg(windows)]
    let moved_prepared = place.stash_prepared(key)?;
    #[cfg(windows)]
    if let Err(error) = write_record(&folder, &record, &Cancel::default()) {
        place.restore_prepared(&moved_prepared);
        return Err(error);
    }
    #[cfg(not(windows))]
    write_record(&folder, &record, &Cancel::default())?;
    remove_file(&folder.join(PENDING))?;
    place.check()?;
    #[cfg(not(windows))]
    if let Err(_leftover) = place.clear_prepared(key, &executable, Some(&record.version)) {}
    #[cfg(windows)]
    let is_old_unused = place.drop_prepared(key, moved_prepared);
    #[cfg(not(windows))]
    let is_old_unused = true;
    if is_old_unused {
        clear_others(&folder, &slot);
    }
    let root = match root.strip_prefix(place.path()) {
        Ok(inside) => data_folder.join(TOOLS).join(inside),
        Err(_elsewhere) => root,
    };
    Ok(record.installed(&build.id, key, root, executable))
}

/// The pending record of the own build `build` whose version is unpacked in its folder and whole,
/// while that release is not the one in use: the version in use stays beside a waiting update.
fn pending_checked(data_folder: &Path, build: &Build) -> Option<(PathBuf, Pending)> {
    let source = Source::of(build);
    let key = source.key();
    let name = folder_name(build, key).ok()?;
    let folder = data_folder.join(TOOLS).join(name);
    let pending = pending_record(&folder, &source)?;
    if let Ok(RecordState::Read(record)) = Record::state(&folder, &source) {
        // A kill between writing the record and removing the pending record leaves the release
        // in use; a newer whole release in use leaves an older waiting one as a leftover.
        let killed = record.sha256 == pending.sha256 && record.version == pending.version;
        let newer = record.version != pending.version
            && (record.published, &record.fraction) > (pending.published, &pending.fraction)
            && matches!(installed_record(data_folder, build), Ok(Some(_)));
        if killed || newer {
            return None;
        }
    }
    let slot = folder.join(fetch::build_slot(pending.folder(), pending.alternate));
    fetch::complete_files(&slot, pending.sha256)?;
    Some((folder, pending))
}

/// Whether anything lies in the own build's maker folder: a record, a pending pick, or files left
/// by a download or an install.
pub fn download_started(data_folder: &Path, build: &Build) -> bool {
    let key = Source::of(build).key();
    let Ok(name) = folder_name(build, key) else {
        return false;
    };
    let folder = data_folder.join(TOOLS).join(name);
    fs::read_dir(&folder).is_ok_and(|mut entries| entries.next().is_some())
}

/// The programs of the own build's version that waits for its program pick, when one is unpacked
/// in its folder and its files are whole.
pub fn pending_programs(data_folder: &Path, build: &Build) -> Option<Vec<String>> {
    pending_checked(data_folder, build).map(|(_, pending)| pending.programs)
}

/// The slot folder name and version of the own build's unpacked version that waits for its
/// program pick, when one is unpacked in its folder and its files are whole.
pub fn pending_of(data_folder: &Path, build: &Build) -> Option<(String, String)> {
    pending_checked(data_folder, build).map(|(_, pending)| {
        let slot = fetch::build_slot(pending.folder(), pending.alternate);
        (slot, pending.version)
    })
}

/// The slot of the whole version in the maker folder `folder` that waits for its program pick,
/// whatever build the settings name.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn waiting_slot(folder: &Path) -> Option<String> {
    let pending = pending_in(folder)?;
    let slot = fetch::build_slot(pending.folder(), pending.alternate);
    fetch::complete_files(&folder.join(&slot), pending.sha256)?;
    Some(slot)
}

/// Reads the pending record of `folder` when this version can use it: of this source and sound.
fn pending_record(folder: &Path, source: &Source) -> Option<Pending> {
    pending_in(folder).filter(|pending| pending.source == *source)
}

/// The pending record in `folder`, whatever source it names, when it is sound.
fn pending_in(folder: &Path) -> Option<Pending> {
    let bytes = fs::read(folder.join(PENDING)).ok()?;
    let pending: Pending = serde_json::from_slice(&bytes).ok()?;
    pending.sound().then_some(pending)
}

/// Replaces the pending record with one rename, after its bytes are on the disk.
fn write_pending(folder: &Path, pending: &Pending, cancel: &Cancel) -> Result<(), InstallError> {
    let (path, new) = (folder.join(PENDING), folder.join(PENDING_NEW));
    remove_file(&new)?;
    let write = || -> io::Result<()> {
        let mut file = File::create_new(&new)?;
        file.write_all(&serde_json::to_vec(pending)?)?;
        file.sync_all()
    };
    write().map_err(|source| on_disk(&new, source))?;
    if cancel.is_cancelled() {
        return Err(InstallError::Cancelled);
    }
    rename_in_use(&new, &path).map_err(|source| on_disk(&path, source))?;
    #[cfg(target_os = "linux")]
    File::open(folder)
        .and_then(|folder| folder.sync_all())
        .map_err(|source| on_disk(folder, source))?;
    Ok(())
}

/// The address a download comes from, for an error that names it.
fn download_address(download: &Download) -> String {
    match download {
        Download::Single(address) => address.clone(),
        Download::Split(split) => split.name.clone(),
    }
}

/// Removes only this source's files. Other sources of the same id keep their own versions.
///
/// # Errors
///
/// [`InstallError`] if the id is invalid, the folder is busy or removal fails.
pub fn remove(data_folder: &DataFolder, build: &Build) -> Result<(), InstallError> {
    refuse_taken(data_folder)?;
    remove_in(data_folder.path(), build)
}

pub(crate) fn remove_in(data_folder: &Path, build: &Build) -> Result<(), InstallError> {
    let key = Source::of(build).key();
    let name = folder_name(build, key)?;
    let place = Place::find(data_folder)?;
    let _claim = Claim::acquire(place.path())?;
    remove_files(&place, &name, key, Path::new(&build.executable))
}

/// Removes the installation a person was shown, and refuses when another one is published by now.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn remove_confirmed(
    data_folder: &DataFolder,
    build: &Build,
    expected: &Installed,
) -> Result<(), InstallError> {
    refuse_taken(data_folder)?;
    let data_folder = data_folder.path();
    let key = Source::of(build).key();
    let name = folder_name(build, key)?;
    let place = Place::find(data_folder)?;
    let _claim = Claim::acquire(place.path())?;
    match installed_state(data_folder, build) {
        Ok(Some(found)) if found == *expected => {}
        #[cfg(windows)]
        Err(UnreadableInstalled::InUse { path }) => return Err(InstallError::InUse { path }),
        _ => {
            return Err(InstallError::Source {
                detail: format!(
                    "the release was selected for a different source of {:?}",
                    build.id
                ),
                id: build.id.clone(),
            });
        }
    }
    remove_files(&place, &name, key, Path::new(&build.executable))
}

/// The caller holds the claim.
fn remove_files(
    place: &Place,
    name: &str,
    key: Sha256,
    executable: &Path,
) -> Result<(), InstallError> {
    let folder = place.path().join(name);
    place.check()?;
    remove_files_in(place, &folder, name, key, executable)
}

#[cfg(not(windows))]
fn remove_files_in(
    place: &Place,
    folder: &Path,
    _name: &str,
    key: Sha256,
    executable: &Path,
) -> Result<(), InstallError> {
    place.check()?;
    // The prepared folder goes while the files that tell what in it is SixStar's remain.
    place.clear_prepared(key, executable, None)?;
    // Without its record the build counts as not installed, whatever a kill leaves of the rest.
    remove_file(&folder.join(INSTALLED))?;
    remove_folder(folder)
}

/// On Windows the record goes first, as on Linux, so that no record is ever left without its
/// files; the version folders are moved aside by names this code made itself, and a file another
/// program still holds ends the removal with every name as it was. What a person put into a
/// version stays there.
#[cfg(windows)]
fn remove_files_in(
    place: &Place,
    folder: &Path,
    _name: &str,
    key: Sha256,
    _executable: &Path,
) -> Result<(), InstallError> {
    // An install refuses a link there: what lies behind it is the person's.
    if fs::symlink_metadata(folder).is_ok_and(|meta| !meta.is_dir()) {
        return Err(on_disk(folder, ErrorKind::NotADirectory.into()));
    }
    let prepared = place.stash_prepared(key)?;
    let record_path = folder.join(INSTALLED);
    let record = match read_whole_in_use(&record_path, release::MAX_ANSWER + list::MAX_LIST) {
        Ok(record) => record,
        Err(error) => {
            place.restore_prepared(&prepared);
            return Err(on_disk(&record_path, error));
        }
    };
    if let Err(error) = remove_file(&record_path) {
        place.restore_prepared(&prepared);
        return Err(error);
    }
    let restore = |moved: &[(PathBuf, PathBuf)]| {
        for (from, to) in moved.iter().rev() {
            if let Err(_back) = rename_in_use(to, from) {}
        }
        if let Some(bytes) = &record
            && let Err(_back) = restore_record(folder, bytes)
        {}
        place.restore_prepared(&prepared);
    };
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(source) if source.kind() == ErrorKind::NotFound => {
            let _is_clear = place.drop_prepared(key, prepared);
            return Ok(());
        }
        Err(source) => {
            restore(&[]);
            return Err(on_disk(folder, source));
        }
    };
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(source) => {
                restore(&moved);
                return Err(on_disk(folder, source));
            }
        };
        let path = entry.path();
        let name = entry.file_name();
        let text = name.to_str().unwrap_or_default();
        let is_version = !text.starts_with('.') || fetch::alternate_version(&name).is_some();
        if !is_version || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let mut aside = folder.join(format!(".removing-{text}"));
        let mut number = 2_u32;
        while fs::symlink_metadata(&aside).is_ok() {
            aside = folder.join(format!(".removing-{text}-{number}"));
            number = number.saturating_add(1);
        }
        if let Err(error) = rename_in_use(&path, &aside) {
            restore(&moved);
            return Err(on_disk(&path, error));
        }
        moved.push((path, aside));
    }
    // As in an install: the next opening finishes the removal.
    if !place.drop_prepared(key, prepared) {
        return Ok(());
    }
    for (from, aside) in &moved {
        if let Err(_leftover) = remove_version_in_use(aside) {}
        if fs::symlink_metadata(aside).is_ok()
            && fs::symlink_metadata(from).is_err()
            && let Err(_back) = rename_in_use(aside, from)
        {}
    }
    if let Err(_leftover) = clear(folder, &[]) {}
    if let Err(_leftover) = fs::remove_dir(folder) {}
    Ok(())
}

/// Puts the record's own bytes back after a refusal, through one rename, as the record was.
#[cfg(windows)]
fn restore_record(folder: &Path, bytes: &[u8]) -> Result<(), InstallError> {
    let (path, new) = (folder.join(INSTALLED), folder.join(INSTALLED_NEW));
    remove_file(&new)?;
    let write = || -> io::Result<()> {
        let mut file = File::create_new(&new)?;
        file.write_all(bytes)?;
        file.sync_all()
    };
    write().map_err(|source| on_disk(&new, source))?;
    rename_in_use(&new, &path).map_err(|source| on_disk(&path, source))
}

/// Finishes or undoes what a kill during a build's install, update or removal left, by the names
/// this code made itself: `.removing-*`, `.keeping-*`, `.work`, a half-written record. The data
/// folder's claim is already held by its caller. Folders named by all the digits of a key are
/// Linux's in a data folder both systems use, and stay as they are. Gives whether anything was
/// changed.
#[cfg(windows)]
pub(crate) fn recover(data_folder: &Path) -> bool {
    let tools = data_folder.join(TOOLS);
    if !fs::symlink_metadata(&tools).is_ok_and(|meta| meta.is_dir()) {
        return false;
    }
    let Ok(_claim) = Claim::acquire(&tools) else {
        return false;
    };
    let makers_root = tools.join(PREPARED);
    let mut keys = BTreeSet::new();
    for (folder, before_key) in [(&tools, "maker-"), (&makers_root, "")] {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if let Some(key) = entry.file_name().to_str()
                && let Some(key) = key.strip_prefix(before_key)
                && is_folder_key(key)
            {
                keys.insert(key.to_owned());
            }
        }
    }
    let mut changed = false;
    for key in keys {
        let maker = tools.join(format!("maker-{key}"));
        // An install refuses a link there: what lies behind it is the person's.
        let is_ours = is_real_folder(&maker);
        changed |= is_ours && restore_version(&maker);
        // The files of an old version tell what in its prepared folder is SixStar's.
        if recover_prepared(&makers_root.join(key), &maker, &mut changed) && is_ours {
            changed |= recover_maker(&maker);
        }
    }
    remove_if_empty(&makers_root) || changed
}

/// Whether a folder lies at `path` itself, and no link to one.
#[cfg(windows)]
fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// Whether the folder is gone now. A link to one stays: Windows would remove it whatever lies
/// behind it.
#[cfg(windows)]
fn remove_if_empty(folder: &Path) -> bool {
    is_real_folder(folder) && fs::remove_dir(folder).is_ok()
}

/// The record in a maker folder, when it is there and this launcher reads it.
#[cfg(windows)]
fn record_in(folder: &Path) -> Option<Record> {
    let bytes = read_whole_in_use(
        &folder.join(INSTALLED),
        release::MAX_ANSWER + list::MAX_LIST,
    )
    .ok()??;
    serde_json::from_slice::<Record>(&bytes)
        .ok()
        .filter(Record::sound)
}

/// Finishes a `.removing-<name>` folder: its build's files go by its own record, and what a
/// person put there takes the version's own name back.
#[cfg(windows)]
fn finish_removing(folder: &Path, aside: &Path) -> bool {
    let removed = remove_version_in_use(aside).is_ok();
    let restored = match aside
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(".removing-"))
    {
        Some(name) => {
            let original = folder.join(name);
            fs::symlink_metadata(aside).is_ok()
                && fs::symlink_metadata(&original).is_err()
                && rename_in_use(aside, &original).is_ok()
        }
        None => false,
    };
    removed || restored
}

/// Gives the version the record names its place back, when a kill during a refused removal left it
/// aside, and says whether it did.
#[cfg(windows)]
fn restore_version(folder: &Path) -> bool {
    let Some(slot) = record_in(folder).map(|record| record.slot()) else {
        return false;
    };
    let (aside, version) = (folder.join(format!(".removing-{slot}")), folder.join(slot));
    fs::symlink_metadata(&aside).is_ok()
        && fs::symlink_metadata(&version).is_err()
        && rename_in_use(&aside, &version).is_ok()
}

/// Finishes or undoes what a kill left in one maker folder, whose version in use has its place.
#[cfg(windows)]
fn recover_maker(folder: &Path) -> bool {
    let mut changed = false;
    let record_path = folder.join(INSTALLED);
    let record_there = fs::symlink_metadata(&record_path).is_ok();
    let record = record_there.then(|| record_in(folder)).flatten();
    for half in [INSTALLED_NEW, PENDING_NEW] {
        let path = folder.join(half);
        if fs::symlink_metadata(&path).is_ok_and(|meta| !meta.is_dir())
            && remove_file_raw(&path).is_ok()
        {
            changed = true;
        }
    }
    let pending = pending_in(folder);
    let pending_slot = pending
        .as_ref()
        .map(|pending| fetch::build_slot(pending.folder(), pending.alternate));
    let Ok(entries) = fs::read_dir(folder) else {
        return changed;
    };
    let slot = record.as_ref().map(Record::slot);
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let text = name.to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !record_there {
            // No record: whatever is left is a removal's, a first install's cut short, or a
            // version waiting for its program, which stays with its pending record.
            if is_dir && fetch::is_work(&name) {
                if remove_tree(&path).is_ok() {
                    changed = true;
                }
            } else if is_dir
                && pending_slot
                    .as_ref()
                    .is_some_and(|slot| is_called(&name, slot))
            {
                continue;
            } else if is_dir && text.starts_with(".removing-") {
                if finish_removing(folder, &path) {
                    changed = true;
                }
            } else if is_dir {
                if remove_version_in_use(&path).is_ok() {
                    changed = true;
                }
            } else if text.starts_with('.') && text != PENDING && remove_file_raw(&path).is_ok() {
                changed = true;
            }
            continue;
        }
        if record.is_none() {
            // A record too damaged to read: only what is surely a killed call's goes.
            if is_dir && fetch::is_work(&name) && remove_tree(&path).is_ok() {
                changed = true;
            }
            continue;
        }
        if is_dir
            && (slot.as_ref().is_some_and(|slot| is_called(&name, slot))
                || pending_slot
                    .as_ref()
                    .is_some_and(|slot| is_called(&name, slot)))
        {
            continue;
        }
        if is_dir && fetch::is_work(&name) {
            if remove_tree(&path).is_ok() {
                changed = true;
            }
        } else if is_dir && text.starts_with(".removing-") {
            if finish_removing(folder, &path) {
                changed = true;
            }
        } else if is_dir {
            if remove_version_in_use(&path).is_ok() {
                changed = true;
            }
        } else if text.starts_with('.')
            && text != INSTALLED
            && text != PENDING
            && remove_file_raw(&path).is_ok()
        {
            changed = true;
        }
    }
    // A folder that still holds something refuses.
    fs::remove_dir(folder).is_ok() || changed
}

/// The name of the prepared folder the record's version starts from and the place of its release
/// below the tools, when that release is whole.
#[cfg(windows)]
fn prepared_for(makers: &Path, maker: &Path, record: &Record) -> Option<(String, PathBuf)> {
    let executable = record
        .program
        .as_deref()
        .map_or_else(|| PathBuf::from(&record.source.executable), PathBuf::from);
    let files = fetch::complete_files(&maker.join(record.slot()), record.sha256)?;
    let root = release_root(&files, &executable).ok()?;
    let longest = prepared_longest(&root, &executable)
        .unwrap_or(0)
        .max(crate::engine::setup::PREPARED_MARK.len());
    let place = root.strip_prefix(maker.parent()?).ok()?.to_owned();
    Some((prepared_name(makers, &record.version, longest), place))
}

/// Finishes or undoes what a kill left in one source's prepared folders. A record that is there and
/// cannot be read now names a version nobody can tell here: its folders stay. Gives whether nothing
/// still held is left of the folders that go.
#[cfg(windows)]
fn recover_prepared(makers: &Path, maker: &Path, changed: &mut bool) -> bool {
    let record = record_in(maker);
    if record.is_none() && has_record(maker) {
        return true;
    }
    let current = record
        .as_ref()
        .and_then(|record| prepared_for(makers, maker, record));
    let is_current = |name: &str| {
        current
            .as_ref()
            .is_some_and(|(current, _)| is_called(OsStr::new(name), current))
    };
    let mut is_clear = true;
    for entry in fs::read_dir(makers).into_iter().flatten().flatten() {
        let path = entry.path();
        let text = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        // What a start moved out of the places of a build's own files.
        if fetch::name_before(&entry.file_name()).is_some() {
            continue;
        }
        let aside = text.strip_prefix(setup::KEEPING);
        if let Some(name) = aside {
            let target = makers.join(name);
            // A repair gives the version before the same name: its links lead to damaged files.
            let fits = is_current(name)
                && setup::prepared_from(&path) == current.as_ref().map(|(_, place)| place.clone());
            if fits && fs::symlink_metadata(&target).is_err() {
                *changed |= rename_in_use(&path, &target).is_ok();
                continue;
            }
        } else if is_current(&text) {
            continue;
        }
        let is_cleared = setup::clear_prepared_folder(&path, maker).is_ok();
        *changed |= is_cleared;
        is_clear &= is_cleared;
        if let Some(name) = aside
            && is_cleared
            && fs::symlink_metadata(&path).is_ok()
            && fs::symlink_metadata(makers.join(name)).is_err()
        {
            *changed |= rename_in_use(&path, &makers.join(name)).is_ok();
        }
    }
    *changed |= remove_if_empty(makers);
    is_clear
}

/// Clears what is left of the prepared folders of the source `key` that no start uses, and gives
/// whether nothing still held is left there: until then the source's versions have to stay, because
/// only their files tell which of that is SixStar's. The caller holds the claim on `tools`.
#[cfg(windows)]
pub(crate) fn settle_prepared(tools: &Path, key: &str) -> bool {
    let maker = tools.join(format!("maker-{key}"));
    recover_prepared(&tools.join(PREPARED).join(key), &maker, &mut false)
}

/// Where this source's versions lie below `tools`.
#[cfg(windows)]
pub(crate) fn maker_folder(tools: &Path, key: Sha256) -> PathBuf {
    tools.join(format!("maker-{}", folder_key(key)))
}

/// Where the folders that `tools` starts this source's versions from lie.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn prepared_folder(tools: &Path, key: Sha256) -> PathBuf {
    tools.join(PREPARED).join(folder_key(key))
}

/// The program that a start of `installed` runs, below the prepared folders of `tools`.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn prepared_program(tools: &Path, installed: &Installed) -> PathBuf {
    let folder = prepared_folder(tools, installed.source);
    #[cfg(windows)]
    let version = {
        let longest = prepared_longest(&installed.root, &installed.executable)
            .unwrap_or(0)
            .max(crate::engine::setup::PREPARED_MARK.len());
        prepared_name(&folder, &installed.version, longest)
    };
    #[cfg(not(windows))]
    let version = installed.version.clone();
    folder.join(version).join(&installed.executable)
}

/// The longest relative place a prepared build folder holds for the release `root` and its
/// `executable`: every entry below `root`, `SDL3.dll` beside the executable, and the mark.
#[cfg(windows)]
fn prepared_longest(root: &Path, executable: &Path) -> Option<usize> {
    fn walk(root: &Path, folder: &Path, longest: &mut usize) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if let Ok(place) = path.strip_prefix(root) {
                *longest = (*longest).max(place.display().to_string().chars().count());
            }
            if entry.file_type()?.is_dir() {
                walk(root, &path, longest)?;
            }
        }
        Ok(())
    }
    let mut longest = 0usize;
    walk(root, root, &mut longest).ok()?;
    let parent = executable.parent().unwrap_or_else(|| Path::new(""));
    let beside = parent.join("SDL3.dll");
    longest = longest
        .max(beside.display().to_string().chars().count())
        .max(crate::engine::setup::PREPARED_MARK.len());
    Some(longest)
}

/// The name of a build version's prepared folder below the makers folder, as [`fitting_name`] gives
/// it for a release whose longest path has `longest` characters. It leaves room for the folder
/// beside it that takes what a start finds in the places of the release's files.
#[cfg(windows)]
pub(crate) fn prepared_name(makers: &Path, version: &str, longest: usize) -> String {
    let beside = fetch::kept_name(1, OsStr::new("")).len();
    fitting_name(makers, version, beside + 1 + longest)
}

/// The name of a build version's folder below its maker's folder, the work on it included. Nobody
/// knows a release's longest path before its download, so the name leaves room for one as deep as
/// larp's own.
#[cfg(windows)]
pub(crate) fn version_folder(maker: &Path, version: &str) -> String {
    /// larp's deepest folder, `bin\shader-replace\nvidia-od\heap-2097152\`, with 113 characters
    /// for a file's name.
    const DEEPEST: usize = 155;
    fitting_name(maker, version, r"..work\new\files\".len() + DEEPEST)
}

#[cfg(not(windows))]
fn version_folder(_maker: &Path, version: &str) -> String {
    version.to_owned()
}

/// A folder name for `version` below `parent`: the version, or the first digits of its SHA-256
/// when a path that goes on for `rest` characters beside the name would reach the 260 of a Windows
/// path.
#[cfg(windows)]
fn fitting_name(parent: &Path, version: &str, rest: usize) -> String {
    const MAX_PATH: usize = 260;
    const MOST_DIGITS: usize = 16;
    // Fewer would soon give two versions one name.
    const LEAST_DIGITS: usize = 6;
    let base = parent.display().to_string().chars().count();
    // The separator before the name, and the end no path may reach.
    let room = MAX_PATH.saturating_sub(base + rest + 2);
    if version.len() <= room.max(LEAST_DIGITS) {
        return version.to_owned();
    }
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, version.as_bytes());
    let mut digits = digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    digits.truncate(room.clamp(LEAST_DIGITS, MOST_DIGITS));
    digits
}

/// The `tools` folder one install or removal works in, made when it is not there. On Linux it can
/// lie behind a person's link: the way there is followed once, and nothing is published or deleted
/// once it leads elsewhere.
struct Place(
    #[cfg(target_os = "linux")] Tools,
    #[cfg(not(target_os = "linux"))] PathBuf,
);

#[cfg(target_os = "linux")]
impl Place {
    fn find(data_folder: &Path) -> Result<Self, InstallError> {
        Tools::find(data_folder)
            .and_then(Tools::made)
            .map(Self)
            .map_err(|error| refused(&data_folder.join(TOOLS), error))
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn check(&self) -> Result<(), InstallError> {
        self.0.check().map_err(|error| refused(self.path(), error))
    }

    /// Takes the start folders of the source's versions away, but the one of `kept` and any that
    /// holds a file of the person's.
    fn clear_prepared(
        &self,
        key: Sha256,
        executable: &Path,
        kept: Option<&str>,
    ) -> Result<(), InstallError> {
        let folder = prepared_folder(self.path(), key);
        setup::clear_prepared(&folder, executable, kept).map_err(|error| match error {
            SetupError::File { path, source } => InstallError::File { path, source },
            SetupError::DiskFull { path } => InstallError::DiskFull { path },
            #[cfg(target_os = "linux")]
            SetupError::Mods(error) => refused(&folder, error),
            #[cfg(windows)]
            SetupError::InUse { path } => InstallError::InUse { path },
            other => on_disk(&folder, io::Error::other(other)),
        })
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
impl Place {
    fn find(data_folder: &Path) -> Result<Self, InstallError> {
        let tools = data_folder.join(TOOLS);
        make_folder(&tools)?;
        Ok(Self(tools))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    #[expect(
        clippy::unnecessary_wraps,
        clippy::unused_self,
        reason = "only Linux follows a link at `tools`"
    )]
    fn check(&self) -> Result<(), InstallError> {
        Ok(())
    }

    #[expect(
        clippy::unnecessary_wraps,
        clippy::unused_self,
        reason = "only Linux starts a maker's build and has a folder for it"
    )]
    fn clear_prepared(
        &self,
        _key: Sha256,
        _executable: &Path,
        _kept: Option<&str>,
    ) -> Result<(), InstallError> {
        Ok(())
    }
}

#[cfg(windows)]
impl Place {
    fn find(data_folder: &Path) -> Result<Self, InstallError> {
        let tools = data_folder.join(TOOLS);
        make_folder(&tools)?;
        Ok(Self(tools))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    #[expect(
        clippy::unnecessary_wraps,
        clippy::unused_self,
        reason = "only Linux follows a link at `tools`"
    )]
    fn check(&self) -> Result<(), InstallError> {
        Ok(())
    }

    /// Moves the start folders of the source's versions aside, still whole, and gives each one's
    /// old and new place: a folder another program holds open stops the act here.
    fn stash_prepared(&self, key: Sha256) -> Result<Vec<(PathBuf, PathBuf)>, InstallError> {
        let folder = prepared_folder(self.path(), key);
        let maker = maker_folder(self.path(), key);
        setup::stash_prepared(&folder, &maker).map_err(|error| match error {
            SetupError::File { path, source } => InstallError::File { path, source },
            SetupError::DiskFull { path } => InstallError::DiskFull { path },
            SetupError::InUse { path } => InstallError::InUse { path },
            other => on_disk(&folder, io::Error::other(other)),
        })
    }

    fn restore_prepared(&self, moved: &[(PathBuf, PathBuf)]) {
        setup::restore_prepared(moved);
    }

    /// Deletes what [`Self::stash_prepared`] moved but what a person put there, and the source's
    /// folder of start folders once it is empty. Gives whether nothing still held is left: until
    /// then the source's versions have to stay.
    fn drop_prepared(&self, key: Sha256, moved: Vec<(PathBuf, PathBuf)>) -> bool {
        let folder = prepared_folder(self.path(), key);
        let is_clear = setup::drop_prepared(moved, &maker_folder(self.path(), key));
        remove_if_empty(&folder);
        // An earlier act can have left one that was held then and is held again now.
        is_clear && !setup::is_half_cleared(&folder)
    }
}

/// Refuses a link at `tools` into the game's files or the launcher's own folders, as a start and a
/// change of the mods do.
#[cfg(target_os = "linux")]
fn refuse_taken(data_folder: &DataFolder) -> Result<(), InstallError> {
    Tools::judged(data_folder)
        .map(drop)
        .map_err(|error| refused(&data_folder.path().join(TOOLS), error))
}

#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "only Linux follows a link at `tools`"
)]
fn refuse_taken(_data_folder: &DataFolder) -> Result<(), InstallError> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn refused(tools: &Path, error: mods::Error) -> InstallError {
    match error {
        mods::Error::File(source) => on_disk(tools, source),
        error => InstallError::Tools(error),
    }
}

pub(crate) fn folder_name(build: &Build, key: Sha256) -> Result<String, InstallError> {
    if !fetch::is_plain_name(&build.id) {
        return Err(InstallError::BadId {
            id: build.id.clone(),
        });
    }
    Ok(format!("maker-{}", folder_key(key)))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    source: Source,
    /// The build's name as the signed list gave it when it was installed; `None` in a record an
    /// older launcher wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    version: String,
    /// The name of its folder where that is not the version: [`version_folder`] cut it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    published: u64,
    fraction: String,
    alternate: bool,
    sha256: Sha256,
    /// What the API said about the file installed, where it came from a lookup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mark: Option<Mark>,
    /// The program an own build installed, below its release root; `None` for a build of the
    /// signed list and in a record an older launcher wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    program: Option<String>,
    /// The archive an own build installed; `None` for a build of the signed list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    /// The rows the build does not take from larp's files, and what it gets for a value it
    /// refuses, as the list last gave them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unread: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    swaps: BTreeMap<String, BTreeMap<String, Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    direct3d: Option<String>,
}

/// The record of an own build's version that is unpacked and waits for its program pick.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    source: Source,
    name: Option<String>,
    version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    published: u64,
    fraction: String,
    alternate: bool,
    sha256: Sha256,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mark: Option<Mark>,
    /// The archive the release named.
    file: String,
    /// The programs found below the release root, in the archive's order.
    programs: Vec<String>,
}

impl Pending {
    fn sound(&self) -> bool {
        fetch::is_plain_name(&self.version)
            && fetch::is_plain_name(self.folder())
            && !self.fraction.ends_with('0')
            && self.fraction.bytes().all(|byte| byte.is_ascii_digit())
            && !self.programs.is_empty()
            && self.programs.iter().all(|program| list::is_inside(program))
            && !self.file.is_empty()
            && !self.file.chars().any(list::is_hidden)
    }

    fn folder(&self) -> &str {
        self.folder.as_deref().unwrap_or(&self.version)
    }
}

/// What a maker folder's `.installed.json` says.
enum RecordState {
    /// No `.installed.json` is there.
    Absent,
    /// The file is there and does not read as a record of this source.
    Unreadable,
    /// The installed version's record.
    Read(Box<Record>),
}

impl Record {
    /// Nothing also where the record does not prove an installation of this source: nothing starts
    /// from it, and a fresh install replaces it.
    fn read(folder: &Path, source: &Source) -> Result<Option<Self>, InstallError> {
        Ok(match Self::state(folder, source)? {
            RecordState::Read(record) => Some(*record),
            RecordState::Absent | RecordState::Unreadable => None,
        })
    }

    /// What `.installed.json` says, keeping a record that is there and cannot be read apart from
    /// one that is not there.
    fn state(folder: &Path, source: &Source) -> Result<RecordState, InstallError> {
        let path = folder.join(INSTALLED);
        match fs::symlink_metadata(folder) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(InstallError::Source {
                    detail: format!(
                        "the release was selected for a different source of {:?}",
                        source.id
                    ),
                    id: source.id.clone(),
                });
            }
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(RecordState::Absent),
            Err(error) => return Err(on_disk(folder, error)),
        }
        let Some(bytes) = read_whole_in_use(&path, release::MAX_ANSWER + list::MAX_LIST)
            .map_err(|error| on_disk(&path, error))?
        else {
            return Ok(RecordState::Absent);
        };
        let record = serde_json::from_slice(&bytes)
            .ok()
            .filter(|record: &Self| record.source == *source && record.sound());
        Ok(match record {
            Some(record) => RecordState::Read(Box::new(record)),
            None => RecordState::Unreadable,
        })
    }

    /// The record in `folder` whatever source it names, when the folder holds one this launcher
    /// reads.
    fn read_any(folder: &Path) -> Option<Self> {
        if !fs::symlink_metadata(folder).is_ok_and(|meta| meta.is_dir()) {
            return None;
        }
        let bytes = read_whole_in_use(
            &folder.join(INSTALLED),
            release::MAX_ANSWER + list::MAX_LIST,
        )
        .ok()??;
        serde_json::from_slice::<Self>(&bytes)
            .ok()
            .filter(Self::sound)
    }

    fn sound(&self) -> bool {
        fetch::is_plain_name(&self.version)
            && fetch::is_plain_name(self.folder())
            && !self.fraction.ends_with('0')
            && self.fraction.bytes().all(|byte| byte.is_ascii_digit())
            && self.source.engine().is_some()
            && self.program.as_deref().is_none_or(list::is_inside)
            && self
                .file
                .as_deref()
                .is_none_or(|file| !file.is_empty() && !file.chars().any(list::is_hidden))
    }

    fn folder(&self) -> &str {
        self.folder.as_deref().unwrap_or(&self.version)
    }

    fn slot(&self) -> String {
        fetch::build_slot(self.folder(), self.alternate)
    }

    fn installed(&self, id: &str, source: Sha256, root: PathBuf, executable: PathBuf) -> Installed {
        Installed {
            source,
            sha256: self.sha256,
            id: id.to_owned(),
            version: self.version.clone(),
            published: self.published,
            fraction: self.fraction.clone(),
            root,
            executable,
            damaged: false,
            rules: Rules {
                unread: self.unread.clone(),
                swaps: self.swaps.clone(),
            },
            direct3d: self.direct3d.clone(),
            // `sound` has read it.
            engine: self.source.engine().unwrap_or_default(),
        }
    }
}

enum Missing {
    Nowhere,
    Twice,
}

/// The folder of the release that holds the executable: the files themselves, or their one
/// folder when every entry lies in it, but never both.
fn release_root(files: &Path, executable: &Path) -> Result<PathBuf, Missing> {
    let at_top = files.join(executable).is_file();
    let wrapper = only_folder(files).filter(|folder| folder.join(executable).is_file());
    match (at_top, wrapper) {
        (true, None) => Ok(files.to_owned()),
        (false, Some(folder)) => Ok(folder),
        (true, Some(_)) => Err(Missing::Twice),
        (false, None) => Err(Missing::Nowhere),
    }
}

/// The one entry of the folder, when it is a folder and not a link.
fn only_folder(files: &Path) -> Option<PathBuf> {
    let mut entries = fs::read_dir(files).ok()?;
    let only = entries.next()?.ok()?;
    if entries.next().is_some() {
        return None;
    }
    only.file_type().ok()?.is_dir().then(|| only.path())
}

/// Replaces the record with one rename, after its bytes are on the disk.
fn write_record(folder: &Path, record: &Record, cancel: &Cancel) -> Result<(), InstallError> {
    let (path, new) = (folder.join(INSTALLED), folder.join(INSTALLED_NEW));
    remove_file(&new)?;
    let write = || -> io::Result<()> {
        let mut file = File::create_new(&new)?;
        file.write_all(&serde_json::to_vec(record)?)?;
        file.sync_all()
    };
    write().map_err(|source| on_disk(&new, source))?;
    if cancel.is_cancelled() {
        return Err(InstallError::Cancelled);
    }
    rename_in_use(&new, &path).map_err(|source| on_disk(&path, source))?;
    #[cfg(target_os = "linux")]
    File::open(folder)
        .and_then(|folder| folder.sync_all())
        .map_err(|source| on_disk(folder, source))?;
    Ok(())
}

/// Deletes everything in the folder but the version in use, its claim, its work and the record:
/// older versions and what killed calls left. A leftover is deleted at the next install, so a
/// failure here is none of the caller's.
fn clear_others(folder: &Path, version: &str) {
    let (lock, work) = (format!(".{version}.lock"), format!(".{version}.work"));
    let kept = [version, &lock, &work, INSTALLED].map(OsStr::new);
    if let Err(_leftover) = clear(folder, &kept) {}
}

/// Whether the entry called `found` in a folder is the one a path with `name` reaches: Windows
/// ignores the case.
fn is_called(found: &OsStr, name: impl AsRef<OsStr>) -> bool {
    if cfg!(windows) {
        same_name(found, name.as_ref())
    } else {
        found == name.as_ref()
    }
}

/// Deletes everything of this launcher's in the folder but what `kept` names: each version by its
/// record, the work on one whole, and the files, whose names all begin with a dot. What cannot be
/// deleted stops nothing; the first failure is given at the end.
fn clear(folder: &Path, kept: &[&OsStr]) -> Result<(), InstallError> {
    let entries = fs::read_dir(folder).map_err(|source| on_disk(folder, source))?;
    let mut outcome = Ok(());
    for entry in entries {
        let entry = entry.map_err(|source| on_disk(folder, source))?;
        let name = entry.file_name();
        if kept.iter().any(|kept| is_called(&name, kept)) {
            continue;
        }
        let path = entry.path();
        let removed = match entry.file_type() {
            Ok(kind) if kind.is_dir() && fetch::is_work(&name) => remove_tree(&path),
            Ok(kind) if kind.is_dir() => remove_version_in_use(&path),
            Ok(_) | Err(_) if name.as_encoded_bytes().starts_with(b".") => remove_file_raw(&path),
            Ok(_) | Err(_) => Ok(()),
        };
        if let Err(source) = removed
            && source.kind() != ErrorKind::NotFound
        {
            outcome = outcome.and_then(|()| Err(on_disk(&path, source)));
        }
    }
    outcome
}

/// The claim on the builds of one data folder, let go when the call or its process ends.
#[derive(Debug)]
pub(crate) struct Claim(File);

impl Claim {
    pub(crate) fn acquire(tools: &Path) -> Result<Self, InstallError> {
        let path = tools.join(CLAIM);
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|source| on_disk(&path, source))?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => Err(InstallError::Busy),
            Err(TryLockError::Error(source)) => Err(on_disk(&path, source)),
        }
    }
}

impl Drop for Claim {
    /// Closing is not enough: a process that another thread forks at this moment holds a copy of
    /// the descriptor until its `exec`.
    fn drop(&mut self) {
        if let Err(_held_until_close) = self.0.unlock() {}
    }
}

#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::create_dir,
    reason = "a missing parent is a data folder that is gone, and must stay missing"
)]
fn make_folder(path: &Path) -> Result<(), InstallError> {
    match fs::create_dir(path) {
        Err(source) if source.kind() != ErrorKind::AlreadyExists => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Removes a source's folder, which stays while a version in it holds something of the person's.
#[cfg(not(windows))]
fn remove_folder(path: &Path) -> Result<(), InstallError> {
    let removed = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            clear(path, &[])?;
            fs::remove_dir(path)
        }
        Ok(_) => remove_tree(path),
        Err(source) => Err(source),
    };
    match removed {
        Err(source)
            if !matches!(
                source.kind(),
                ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Err(on_disk(path, source))
        }
        Ok(()) | Err(_) => Ok(()),
    }
}

fn remove_file(path: &Path) -> Result<(), InstallError> {
    match remove_file_raw(path) {
        Err(source) if source.kind() != ErrorKind::NotFound => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Removes a file, waiting on Windows while another program keeps it open.
fn remove_file_raw(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(path, || fs::remove_file(path))
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(path)
    }
}

/// Reads a file whole, waiting on Windows while another program keeps it open.
fn read_whole_in_use(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(path, || list::read_whole(path, limit))
    }
    #[cfg(not(windows))]
    {
        list::read_whole(path, limit)
    }
}

/// Removes a folder and all below it, waiting on Windows while another program keeps one of its
/// files open.
fn remove_tree(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(path, || fs::remove_dir_all(path))
    }
    #[cfg(not(windows))]
    {
        fs::remove_dir_all(path)
    }
}

/// Renames a file or folder, waiting on Windows while another program keeps it open.
fn rename_in_use(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(from, || fs::rename(from, to))
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to)
    }
}

/// Deletes a version entry by entry, waiting on Windows while another program keeps a file open.
fn remove_version_in_use(version: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(version, || fetch::remove_version(version))
    }
    #[cfg(not(windows))]
    {
        fetch::remove_version(version)
    }
}

fn on_disk(path: &Path, source: io::Error) -> InstallError {
    #[cfg(windows)]
    if crate::engine::saves::is_in_use(path, &source) {
        return InstallError::InUse {
            path: path.to_owned(),
        };
    }
    let path = path.to_owned();
    match source.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => InstallError::DiskFull { path },
        _ => InstallError::File { path, source },
    }
}

/// Why a lookup found no release to offer. The text of the repository's answer in it is
/// shortened and quoted.
#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    #[error("cancelled")]
    Cancelled,
    /// The repository link cannot be used here: it is not a repository address, or a larp from
    /// it has no start on this system yet.
    #[error("{detail}")]
    Repository { repository: String, detail: String },
    /// The address's host names this computer or a private network, so the lookup refuses it.
    #[error("{address} names this computer or a private network")]
    PrivateNetwork { address: String },
    #[error("no connection to {address}: {detail}")]
    NoConnection { address: String, detail: String },
    #[error("{address} answered with HTTP status {status}")]
    Status { address: String, status: u16 },
    #[error("{address} sent no whole answer within {limit} ms")]
    Slow { address: String, limit: u128 },
    #[error("{address} sent no release list: {detail}")]
    Unreadable {
        address: String,
        detail: String,
        /// A release list was received but cannot authorize a package.
        refused: bool,
    },
    #[error("{repository} has no release that is not a test release")]
    NoRelease { repository: String },
    #[error("the release {version:?} of {repository} cannot be a folder name")]
    BadVersion { repository: String, version: String },
    /// `build` is the build's name as the list names it, which the window says beside the release.
    #[error("the release {version:?} of {repository} has no archive")]
    NoArchive {
        build: String,
        repository: String,
        version: String,
    },
    #[error("the release {version:?} of {repository} has more than one archive: {names:?}")]
    SeveralArchives {
        build: String,
        repository: String,
        version: String,
        names: Vec<String>,
    },
}

/// Why a build is not installed or removed. The version that was in use before stays in use.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("cancelled")]
    Cancelled,
    #[error("another launcher is installing or removing a build")]
    Busy,
    #[error("the build id {id:?} cannot be part of a folder name")]
    BadId { id: String },
    /// The release was selected for a different source, or its larp has no start on this system
    /// yet.
    #[error("{detail}")]
    Source { id: String, detail: String },
    #[error("cannot get {id} {version:?}: {source}")]
    Fetch {
        id: String,
        version: String,
        source: Box<FetchError>,
    },
    #[error("the release {version:?} of {id} has no {executable}")]
    NoExecutable {
        id: String,
        version: String,
        executable: String,
    },
    #[error("the release {version:?} of {id} holds {executable} both at its top and in its folder")]
    TwoExecutables {
        id: String,
        version: String,
        executable: String,
    },
    /// An own build's release holds no program for Windows: no file that ends in `.exe` and
    /// begins with `MZ`.
    #[error("no program for Windows is in {file}")]
    NoProgram { file: String },
    /// No version of this own build waits for its program pick.
    #[error("no version of {id} waits for its program")]
    NoPending { id: String },
    /// A link at `tools` that leads to no folder of its own, or elsewhere by now.
    #[cfg(target_os = "linux")]
    #[error(transparent)]
    Tools(mods::Error),
    /// Another program keeps a file of the build open past the wait.
    #[error("a file is in use: {}", path.display())]
    InUse { path: PathBuf },
    #[error("the disk is full at {}", path.display())]
    DiskFull { path: PathBuf },
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
}

#[cfg(test)]
#[path = "../../tests/builds/mod.rs"]
pub(crate) mod tests;

#[cfg(all(test, any(target_os = "linux", windows)))]
#[path = "../../tests/unit/own_source.rs"]
mod own_source;

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_prepared_folder_of_an_own_build_follows_its_own_program() {
        let dir = tempfile::tempdir().expect("a test folder");
        let data = dir.path().join("data");
        let build = own::build_of("https://forge.example/maker/larp", Some("tool.exe"))
            .expect("an own build");
        let source = Source::of(&build);
        let key = source.key();
        let folder = folder_name(&build, key).expect("a folder");
        let maker = data.join(TOOLS).join(&folder);
        let slot = maker.join("v1");
        let files = slot.join("files");
        fs::create_dir_all(&files).expect("the release's folder");
        fs::write(files.join("tool.exe"), b"MZ tool").expect("write the program");
        let sha = Sha256::from([3; 32]);
        fs::write(
            slot.join("record.json"),
            serde_json::to_vec(&json!({"sha256": sha, "kind": "Zip", "entries": []}))
                .expect("record JSON"),
        )
        .expect("write the record");
        let makers = data.join(TOOLS).join(PREPARED).join(folder_key(key));
        let record = Record {
            source,
            name: Some("larp".to_owned()),
            version: "v1".to_owned(),
            folder: None,
            published: 1,
            fraction: String::new(),
            alternate: false,
            sha256: sha,
            mark: None,
            program: Some("tool.exe".to_owned()),
            file: Some("fast.zip".to_owned()),
            unread: Vec::new(),
            swaps: BTreeMap::new(),
            direct3d: None,
        };
        let (_, place) = prepared_for(&makers, &maker, &record)
            .expect("the prepared folder of the picked program");
        assert_eq!(place, PathBuf::from(format!("{folder}/v1/files")));
    }

    #[test]
    fn recovering_keeps_the_version_waiting_for_its_program_beside_the_one_in_use() {
        let folder = tempfile::tempdir().expect("a test folder");
        let maker = folder.path().join("maker");
        let source = own_source("https://forge.example/maker/larp");
        let sha_installed = Sha256::from([1; 32]);
        let sha_waiting = Sha256::from([2; 32]);
        let record = Record {
            source: source.clone(),
            name: Some("larp".to_owned()),
            version: "v1".to_owned(),
            folder: None,
            published: 1,
            fraction: String::new(),
            alternate: false,
            sha256: sha_installed,
            mark: None,
            program: Some("game.exe".to_owned()),
            file: Some("fast.zip".to_owned()),
            unread: Vec::new(),
            swaps: BTreeMap::new(),
            direct3d: None,
        };
        let pending = Pending {
            source,
            name: Some("larp".to_owned()),
            version: "v2".to_owned(),
            folder: None,
            published: 2,
            fraction: String::new(),
            alternate: false,
            sha256: sha_waiting,
            mark: None,
            file: "fast.zip".to_owned(),
            programs: vec!["alpha.exe".to_owned(), "beta.exe".to_owned()],
        };
        fs::create_dir_all(maker.join("v1/files")).expect("the version in use");
        fs::create_dir_all(maker.join("v2/files")).expect("the waiting version");
        fs::write(maker.join("v1/files/game.exe"), b"MZ game").expect("the program");
        fs::write(maker.join("v2/files/alpha.exe"), b"MZ alpha").expect("the waiting program");
        fs::write(
            maker.join(INSTALLED),
            serde_json::to_vec(&record).expect("the installed record"),
        )
        .expect("write the installed record");
        fs::write(
            maker.join(PENDING),
            serde_json::to_vec(&pending).expect("the pending record"),
        )
        .expect("write the pending record");
        recover_maker(&maker);
        assert!(
            maker.join("v1/files/game.exe").is_file(),
            "the version in use stays"
        );
        assert!(
            maker.join("v2/files/alpha.exe").is_file(),
            "the waiting version stays"
        );
        assert!(maker.join(PENDING).is_file(), "the pending record stays");
    }
}
