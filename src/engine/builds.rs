//! Builds beside larp's official release, each from its maker's newest release in the repository
//! the signed list names, and the larp from the repository link the person typed.
//!
//! A source has its own `tools/maker-<digest>/`, including unfinished downloads. Its
//! `.installed.json` names the source, the version in use and the name the list gave it when it
//! was installed. Only a complete version with the
//! selected executable replaces it, with one rename. A maker's checksums protect transfers,
//! not against the maker: the signed list pins no digest for these downloads, and the larp of a
//! person's repository is only bound by the size and digest its API announces.

mod release;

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
use crate::engine::list::{self, Build, CardMaker, System};
#[cfg(target_os = "linux")]
use crate::engine::mods::{self, Tools};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::setup::{self, SetupError};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::setup::{Files, FilesError};
use crate::engine::state::{DataFolder, Settings};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::update::Updates;

pub(crate) use release::{Pace, is_archive};

const TOOLS: &str = "tools";
const INSTALLED: &str = ".installed.json";
const INSTALLED_NEW: &str = ".installed.json.new";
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
    /// Fields a newer launcher wrote. The settings keep them, and such a source equals none that
    /// this launcher reads from the list, so it proves nothing here.
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl Source {
    /// Display text, list order, eligibility and the release version do not select a source.
    pub fn of(build: &Build) -> Self {
        Self {
            id: build.id.clone(),
            repository: build.repository.clone(),
            executable: build.executable.clone(),
            tag_prefix: build.tag_prefix.clone(),
            archive_name: build.archive_name.clone(),
            archive_parts: build.archive_parts,
            unknown: Map::new(),
        }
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
        Some(Build {
            id: self.id.clone(),
            name: self.id.clone(),
            line: String::new(),
            repository: self.repository.clone(),
            executable: self.executable.clone(),
            tag_prefix: self.tag_prefix.clone(),
            archive_name: self.archive_name.clone(),
            archive_parts: self.archive_parts,
            systems: vec![THIS_SYSTEM],
            makers: Vec::new(),
            not_makers: Vec::new(),
        })
    }
}

/// The repository link `link` names as `https://host/owner/name`: the host in lower case and the
/// optional trailing `/` and `.git` gone. `None` for any other link.
fn normalize_repository(link: &str) -> Option<String> {
    if !list::is_repository_link(link) {
        return None;
    }
    let (host, rest) = link.strip_prefix("https://")?.split_once('/')?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    Some(format!(
        "https://{}/{owner}/{name}",
        host.to_ascii_lowercase()
    ))
}

/// One `list::Build` made on the spot for the repository link the person typed: larp's program
/// (`bin/larp.exe`) and larp's release file chosen by name for this system and card maker, with
/// no maker rule beside that.
///
/// # Errors
///
/// [`LookupError::Repository`] when `link` is not a repository link.
pub fn larp_build(link: &str) -> Result<Build, LookupError> {
    let repository = normalize_repository(link).ok_or_else(|| {
        let repository = list::excerpt(link);
        LookupError::Repository {
            detail: format!(
                "{repository} is not a public repository address like https://host/owner/name"
            ),
            repository,
        }
    })?;
    Ok(Build {
        id: LARP.to_owned(),
        name: LARP.to_owned(),
        line: String::new(),
        repository,
        executable: LARP_EXECUTABLE.to_owned(),
        tag_prefix: None,
        archive_name: None,
        archive_parts: None,
        systems: vec![THIS_SYSTEM],
        makers: Vec::new(),
        not_makers: Vec::new(),
    })
}

/// The id the saves layer, the shader cache and the played record know the larp of a person's
/// repository by: from its source key, so two links never share one and none is the official
/// larp's `None`. Half the key's hex digits keep every folder name short.
#[cfg(target_os = "linux")]
pub(crate) fn repository_larp_id(source: Sha256) -> String {
    let key = source.to_string();
    format!("larp-{}", &key[..32])
}

/// Whether `installed` is the larp of a person's repository: larp's own program with no maker
/// rule.
pub(crate) fn is_repository_larp(installed: &Installed) -> bool {
    installed.id == LARP && installed.executable == Path::new(LARP_EXECUTABLE)
}

/// Whether `build` is the larp of a person's repository: larp's own program and no maker rule.
pub(crate) fn is_repository_larp_build(build: &Build) -> bool {
    build.id == LARP && build.executable == LARP_EXECUTABLE
}

/// The id the saves layer and the shader cache know `installed` by: a build of the signed list
/// keeps its id, and a repository larp has its own from its source.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn installed_saves_id(installed: &Installed) -> String {
    #[cfg(target_os = "linux")]
    if is_repository_larp(installed) {
        return repository_larp_id(installed.source);
    }
    installed.id.clone()
}

/// The id the saves layer and the shader cache know the build a start with these settings uses
/// by: the signed list's chosen build, or a repository link's larp from its source, installed or
/// not; `None` for the official larp. Outside Linux no repository larp starts, so only a chosen
/// build is named.
pub fn saves_build_id(settings: &Settings, _data_folder: &Path) -> Option<String> {
    if let Some(id) = &settings.build {
        return Some(id.clone());
    }
    #[cfg(target_os = "linux")]
    {
        let link = settings.sources.valid_larp_repository()?;
        let build = larp_build(link).ok()?;
        Some(repository_larp_id(Source::of(&build).key()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Whether the person confirmed the unchecked larp `build` gives, after the warning.
pub fn larp_confirmed(settings: &Settings, build: &Build) -> bool {
    settings.confirmed_larp.as_ref() == Some(&Source::of(build))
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
    InUse { id: String, name: Option<String> },
    /// A file the installed version's record names is missing or of another size, so the start
    /// needs a fresh install.
    Incomplete { name: String },
    /// The list keeps the build for other systems.
    NotForSystem { name: String, systems: Vec<System> },
    /// The list keeps the build for other graphics cards.
    NotForCard { name: String, cards: OtherCards },
}

/// The installed version of the build `settings.build` names, when the list in use names it for
/// this computer, or the person agreed to try it, and the person confirmed its source after the
/// warning.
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
    let listed = updates.with_lists(|lists| {
        lists
            .current()
            .builds
            .iter()
            .find(|build| build.id == id)
            .cloned()
    });
    let Some(build) = listed else {
        return Err(ChoiceError::NotInstalled {
            id: id.to_owned(),
            name: None,
        });
    };
    let standing = standing(&build, card, settings);
    match &standing {
        Standing::Fits | Standing::Tried(_) => {}
        Standing::MayTry(Fit::OtherSystems { systems, .. }) => {
            return Err(ChoiceError::NotForSystem {
                name: build.name.clone(),
                systems: systems.clone(),
            });
        }
        Standing::MayTry(Fit::OtherCards(cards)) => {
            return Err(ChoiceError::NotForCard {
                name: build.name.clone(),
                cards: cards.clone(),
            });
        }
        Standing::MayTry(Fit::Fits) => {
            return Err(ChoiceError::NotInstalled {
                id: id.to_owned(),
                name: Some(build.name.clone()),
            });
        }
    }
    let source = Source::of(&build);
    let confirmed = settings.warned_sources.get(id) == Some(&source)
        && (standing.fits() || settings.tried_sources.get(id) == Some(&source));
    if !confirmed {
        return Err(ChoiceError::NotInstalled {
            id: id.to_owned(),
            name: Some(build.name.clone()),
        });
    }
    match installed_state(data_folder, &build) {
        Ok(Some(installed)) if installed.damaged => Err(ChoiceError::Incomplete {
            name: build.name.clone(),
        }),
        Ok(Some(installed)) => Ok(Some(installed)),
        Ok(None) | Err(UnreadableInstalled::Unreadable) => Err(ChoiceError::NotInstalled {
            id: id.to_owned(),
            name: Some(build.name.clone()),
        }),
        #[cfg(windows)]
        Err(UnreadableInstalled::InUse { .. }) => Err(ChoiceError::InUse {
            id: id.to_owned(),
            name: Some(build.name.clone()),
        }),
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
    #[cfg_attr(
        all(windows, not(test)),
        expect(
            dead_code,
            reason = "the public lookup refuses on Windows; the tests still drive it"
        )
    )]
    mark: Mark,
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
}

/// What a build's card offers to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    /// The download's size in bytes.
    pub size: u64,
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
    /// async runtime. On Windows a repository link has no start yet, so it answers that and
    /// asks nothing.
    pub fn look_up(&mut self, build: &Build, cancel: &Cancel) -> Result<&Release, LookupError> {
        #[cfg(windows)]
        if is_repository_larp_build(build) {
            return Err(not_on_this_system(build));
        }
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
    })
}

/// What the person's larp repository offers against the larp installed from it: a newer release,
/// or other bytes under the installed tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    /// The version installed when the repository answered; `None` before the first install.
    pub from: Option<String>,
    /// The release's tag, which the installed version becomes.
    pub to: String,
    /// The name of the release's archive.
    pub asset: String,
    /// The archive's size in bytes.
    pub size: u64,
    /// The installed tag came back with other bytes than the ones installed.
    pub changed: bool,
    pub(crate) release: Release,
    pub(crate) mark: Mark,
}

/// Asks `build`'s repository for its newest release and picks larp's file for `system` and a card
/// of `maker`, without downloading it, then compares what it found with the larp installed from
/// `build` in `data_folder`. `None` when that larp is this release with the same bytes.
///
/// Blocks until the repository answered, so it belongs on a thread of its own, outside any async
/// runtime. On Windows a repository link has no start yet, so this answers that and downloads
/// nothing.
///
/// # Errors
///
/// [`LookupError`] when the repository cannot be asked or names no file the launcher takes for
/// `system` and `maker`.
pub fn larp_update(
    data_folder: &Path,
    build: &Build,
    system: System,
    maker: Option<CardMaker>,
    cancel: &Cancel,
) -> Result<Option<Update>, LookupError> {
    #[cfg(windows)]
    {
        let _ = (data_folder, system, maker, cancel);
        Err(not_on_this_system(build))
    }
    #[cfg(not(windows))]
    larp_update_with(&Pace::RELEASED, data_folder, build, system, maker, cancel)
}

/// Why the larp of a repository link cannot be used on Windows yet, as every function there says
/// it.
#[cfg(windows)]
fn not_on_this_system(build: &Build) -> LookupError {
    LookupError::Repository {
        repository: build.repository.clone(),
        detail: format!(
            "the larp from {} cannot start on this system yet",
            build.repository
        ),
    }
}

#[cfg_attr(
    all(windows, not(test)),
    expect(
        dead_code,
        reason = "the public lookup refuses on Windows; the tests still drive it"
    )
)]
pub(crate) fn larp_update_with(
    pace: &Pace,
    data_folder: &Path,
    build: &Build,
    system: System,
    maker: Option<CardMaker>,
    cancel: &Cancel,
) -> Result<Option<Update>, LookupError> {
    let Found { release, mark } =
        release::newest_for(pace, build, release::Select::Larp { system, maker }, cancel)?;
    let offer = |from: Option<String>, changed: bool| Update {
        from,
        to: release.version.clone(),
        asset: release.asset.clone(),
        size: release.size,
        changed,
        release: release.clone(),
        mark: mark.clone(),
    };
    let Ok(Some((installed, record))) = installed_record(data_folder, build) else {
        return Ok(Some(offer(None, false)));
    };
    if installed.version == release.version {
        let changed = record.mark.as_ref().is_some_and(|old| *old != mark);
        return Ok(changed.then(|| offer(Some(installed.version), true)));
    }
    if (release.published, &release.fraction) > (installed.published, &installed.fraction) {
        Ok(Some(offer(Some(installed.version), false)))
    } else {
        Ok(None)
    }
}

/// Installs the release `update` names as `build`'s version in use, without a signed size or
/// SHA-256: the API's size bounds the download and the SHA-256 computed over its bytes goes into
/// the record. When the API announced a `sha256:` digest, bytes that do not match it are refused.
///
/// Blocks until then, so it belongs on a thread of its own, outside any async runtime; `progress`
/// is called on that thread.
///
/// # Errors
///
/// As [`install`].
pub fn install_update(
    data_folder: &DataFolder,
    build: &Build,
    update: &Update,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Installed, InstallError> {
    #[cfg(windows)]
    {
        let _ = (data_folder, update, cancel, progress);
        Err(InstallError::Source {
            id: build.id.clone(),
            detail: format!(
                "the larp from {} cannot start on this system yet",
                build.repository
            ),
        })
    }
    #[cfg(not(windows))]
    {
        refuse_taken(data_folder)?;
        install_update_with(
            &Conduct::RELEASED,
            data_folder.path(),
            build,
            update,
            cancel,
            progress,
        )
    }
}

/// The build's installed version, when one is complete in the data folder and holds the executable
/// the list names for it. A version whose record-named files are missing or changed is still
/// installed here, with [`Installed::damaged`] set, so Storage and the Builds page keep it until a
/// fresh install repairs it. Asks no network and changes nothing.
pub fn installed(data_folder: &Path, build: &Build) -> Option<Installed> {
    installed_state(data_folder, build).ok().flatten()
}

/// What the data folder holds of `build`'s version in use.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InstalledCheck {
    /// The version is whole: its record reads, its files are there as the record names them and
    /// the executable the list names is found.
    Ready(Box<Installed>),
    /// No version is installed here: no record, a record of another source or one that cannot be
    /// read, or a files folder that is gone.
    Absent,
    /// A version is installed, and a file its record names is missing or of another size.
    Broken,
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

/// Whether the build is whole, absent or has lost files its record names. Asks no network, reads
/// names and sizes only and changes nothing.
#[cfg(target_os = "linux")]
pub(crate) fn installed_check(data_folder: &Path, build: &Build) -> InstalledCheck {
    match installed_found(data_folder, build) {
        Ok(InstalledFound::Ready(installed, _record)) => InstalledCheck::Ready(installed),
        Ok(InstalledFound::Absent) | Err(UnreadableInstalled::Unreadable) => InstalledCheck::Absent,
        Ok(InstalledFound::Broken(_, _)) => InstalledCheck::Broken,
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
    let executable = PathBuf::from(&build.executable);
    let root = release_root(&files, &executable).ok();
    if !fetch::fits_record(&slot) {
        let root = root.unwrap_or_else(|| files.clone());
        let mut installed = record.installed(key, root, executable);
        installed.damaged = true;
        return Ok(InstalledFound::Broken(
            Box::new(installed),
            Box::new(record),
        ));
    }
    let Some(root) = root else {
        return Ok(InstalledFound::Absent);
    };
    let installed = record.installed(key, root, executable);
    Ok(InstalledFound::Ready(Box::new(installed), Box::new(record)))
}

/// How the larp of the repository the person named stands for a start.
enum Choice {
    /// No link is set, the link names no repository, a build of the signed list is chosen, or
    /// this system has no start for a larp from a repository: the official larp starts.
    Official,
    /// The repository's larp is installed and confirmed: it starts in larp's place.
    #[cfg(target_os = "linux")]
    Ready(Box<Build>, Installed),
    /// The repository's larp is not installed here yet.
    #[cfg(target_os = "linux")]
    NotInstalled(Build),
    /// The repository's larp is installed here, and a file its record names is missing or of
    /// another size.
    #[cfg(target_os = "linux")]
    Incomplete(Build),
    /// The repository's larp is installed here, and the person has not confirmed it.
    #[cfg(target_os = "linux")]
    NotConfirmed(Build),
}

/// The one rule for which larp a start uses: `--play`, `print-start`, the window's Play, the
/// storage pages and the run log all read it.
fn larp_choice(settings: &Settings, data_folder: &Path) -> Choice {
    if settings.build.is_some() {
        return Choice::Official;
    }
    let Some(link) = settings.sources.valid_larp_repository() else {
        return Choice::Official;
    };
    // No larp from a repository starts outside Linux yet. The page is right that a saved link
    // changes nothing outside its own Sources row there, the files a data folder shared with Linux
    // may hold included: the official larp starts as if no link were set.
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (link, data_folder);
        Choice::Official
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(build) = larp_build(link) else {
            return Choice::Official;
        };
        match installed_check(data_folder, &build) {
            InstalledCheck::Absent => Choice::NotInstalled(build),
            InstalledCheck::Broken => Choice::Incomplete(build),
            InstalledCheck::Ready(installed) if larp_confirmed(settings, &build) => {
                Choice::Ready(Box::new(build), *installed)
            }
            InstalledCheck::Ready(_) => Choice::NotConfirmed(build),
        }
    }
}

/// The larp from the person's repository that a start uses: the build its link gives and the
/// version installed and confirmed for it. `None` when the official larp starts, a build of the
/// signed list is the one chosen, or the link names no repository; on Windows no repository larp
/// starts yet, so it is `None` there too.
pub fn larp_in_use(settings: &Settings, data_folder: &Path) -> Option<(Build, Installed)> {
    match larp_choice(settings, data_folder) {
        #[cfg(target_os = "linux")]
        Choice::Ready(build, installed) => Some((*build, installed)),
        _ => None,
    }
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
            if known.contains(&key) || folder != name {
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
pub(crate) fn has_record(folder: &Path) -> bool {
    fs::symlink_metadata(folder.join(INSTALLED)).is_ok()
}

/// Why the files of a start cannot be chosen.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StartError {
    /// The signed list, or the build the person chose from it, cannot give the start its files.
    #[error(transparent)]
    Files(#[from] FilesError),
    /// The person named a larp repository whose larp is not installed here yet: a command start
    /// downloads nothing.
    #[error(
        "the game is not set up: the larp from {repository} is not installed yet; get it in \
         SixStar's window"
    )]
    LarpNotInstalled { repository: String },
    /// The larp from the person's repository is installed here, and a file its record names is
    /// missing or of another size: only a fresh install of it can start.
    #[error(
        "the larp from {repository} has files missing or changed; install it again in SixStar's \
         window"
    )]
    LarpIncomplete { repository: String },
    /// The larp from the person's repository is installed here, and the person has not confirmed
    /// it after the warning.
    #[error("the larp from {repository} is not confirmed")]
    LarpNotConfirmed { repository: String },
}

/// The files of the next start: the signed list's for `card`, with the build the person chose
/// from it, or the larp of the repository they named, in larp's place. Reads the disk only:
/// downloads nothing and asks no host.
///
/// `--play`, `print-start`, the window's Play and the storage pages all ask this one function
/// which larp a start uses.
///
/// # Errors
///
/// [`StartError::Files`] when the list names nothing a start needs or the chosen build is
/// unavailable, and [`StartError::LarpNotInstalled`], [`StartError::LarpIncomplete`] or
/// [`StartError::LarpNotConfirmed`] when the named repository's larp cannot start here.
#[cfg(target_os = "linux")]
pub fn start_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<Files, StartError> {
    let files = Files::for_start_chosen(updates, card, settings, data_folder)?;
    apply_larp(files, settings, data_folder)
}

/// As [`start_files`] for the version before a yes the person has not started: `None` while no
/// yes waits with a version before it.
#[cfg(target_os = "linux")]
pub fn start_files_before(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Option<Result<Files, StartError>> {
    Files::for_start_before(updates, card, settings, data_folder).map(|result| {
        let files = result?;
        apply_larp(files, settings, data_folder)
    })
}

/// Puts the larp of the person's repository in larp's place in `files`, or gives why it cannot
/// start: a link that names no repository, and an older settings file without one, leave the
/// official larp's files as they are.
#[cfg(target_os = "linux")]
fn apply_larp(
    mut files: Files,
    settings: &Settings,
    data_folder: &Path,
) -> Result<Files, StartError> {
    if settings.build.is_some() || files.build.is_some() {
        return Ok(files);
    }
    match larp_choice(settings, data_folder) {
        Choice::Official => Ok(files),
        Choice::Ready(_, installed) => {
            files.build = Some(installed);
            Ok(files)
        }
        Choice::NotInstalled(build) => Err(StartError::LarpNotInstalled {
            repository: build.repository,
        }),
        Choice::Incomplete(build) => Err(StartError::LarpIncomplete {
            repository: build.repository,
        }),
        Choice::NotConfirmed(build) => Err(StartError::LarpNotConfirmed {
            repository: build.repository,
        }),
    }
}

/// As [`start_files`] on Windows, where no larp from a repository starts yet: a saved link
/// changes nothing outside its own Sources row, so the official larp's files stand in larp's
/// place as if no link were set, whatever files the data folder holds.
#[cfg(windows)]
pub fn start_files(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Result<Files, StartError> {
    Files::for_start_chosen(updates, card, settings, data_folder).map_err(StartError::Files)
}

/// As [`start_files_before`] on Windows.
#[cfg(windows)]
pub fn start_files_before(
    updates: &Updates,
    card: Option<&Card>,
    settings: &Settings,
    data_folder: &Path,
) -> Option<Result<Files, StartError>> {
    Files::for_start_before(updates, card, settings, data_folder)
        .map(|result| result.map_err(StartError::Files))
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
    install_inner(conduct, data_folder, build, release, None, cancel, progress)
}

#[cfg_attr(
    all(windows, not(test)),
    expect(
        dead_code,
        reason = "the public install refuses on Windows; the tests still drive it"
    )
)]
pub(crate) fn install_update_with(
    conduct: &Conduct,
    data_folder: &Path,
    build: &Build,
    update: &Update,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Installed, InstallError> {
    install_inner(
        conduct,
        data_folder,
        build,
        &update.release,
        Some(&update.mark),
        cancel,
        progress,
    )
}

fn install_inner(
    conduct: &Conduct,
    data_folder: &Path,
    build: &Build,
    release: &Release,
    mark: Option<&Mark>,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<Installed, InstallError> {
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
    // Two tags differing only in case can name the same folder on disk.
    let alternate = previous
        .as_ref()
        .is_some_and(|old| !old.alternate && old.folder().eq_ignore_ascii_case(&version_folder));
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
    let record = Record {
        source,
        name: Some(build.name.clone()),
        version: release.version.clone(),
        folder: (version_folder != release.version).then_some(version_folder),
        published: release.published,
        fraction: release.fraction.clone(),
        alternate,
        sha256,
        mark: mark.cloned(),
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
    let executable = PathBuf::from(&build.executable);
    let root = release_root(&files, &executable).map_err(|missing| {
        if let Err(_leftover) = fetch::remove_version(&candidate) {}
        let (id, version) = (build.id.clone(), release.version.clone());
        let executable = build.executable.clone();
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
    if let Some(old) = previous
        && old.version == record.version
        && old.sha256 == sha256
        && old.published == record.published
        && old.fraction == record.fraction
        && old.mark == record.mark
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
        return Ok(current);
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
    place.check()?;
    // The files of an old version tell what in its prepared folder is SixStar's, so the version
    // stays, until the next install or opening, while something of that folder is still held.
    #[cfg(windows)]
    let is_old_unused = place.drop_prepared(key, moved_prepared);
    #[cfg(not(windows))]
    let is_old_unused = true;
    if is_old_unused {
        clear_others(&folder, &slot);
    }
    // As above, a leftover goes with the next install.
    #[cfg(not(windows))]
    if let Err(_leftover) = place.clear_prepared(key, &executable, Some(&record.version)) {}
    // As [`installed`] names it, whatever a link at `tools` leads to.
    let root = match root.strip_prefix(place.path()) {
        Ok(inside) => data_folder.join(TOOLS).join(inside),
        Err(_elsewhere) => root,
    };
    Ok(record.installed(key, root, executable))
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
    // Without its record the build counts as not installed, whatever a kill leaves of the rest.
    remove_file(&folder.join(INSTALLED))?;
    remove_folder(folder)?;
    place.check()?;
    place.clear_prepared(key, executable, None)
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
    let half = folder.join(INSTALLED_NEW);
    if fs::symlink_metadata(&half).is_ok_and(|meta| !meta.is_dir())
        && remove_file_raw(&half).is_ok()
    {
        changed = true;
    }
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
            // No record: whatever is left is a removal's, or a first install's cut short.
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
            } else if text.starts_with('.') && remove_file_raw(&path).is_ok() {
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
        if is_dir && slot.as_ref().is_some_and(|slot| is_called(&name, slot)) {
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
        } else if text.starts_with('.') && text != INSTALLED && remove_file_raw(&path).is_ok() {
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
    let executable = PathBuf::from(&record.source.executable);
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
#[cfg_attr(
    all(windows, not(test)),
    expect(
        dead_code,
        reason = "Linux's run log and Windows' tests name the prepared program; setup reports it"
    )
)]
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
    }

    fn folder(&self) -> &str {
        self.folder.as_deref().unwrap_or(&self.version)
    }

    fn slot(&self) -> String {
        fetch::build_slot(self.folder(), self.alternate)
    }

    fn installed(&self, source: Sha256, root: PathBuf, executable: PathBuf) -> Installed {
        Installed {
            source,
            sha256: self.sha256,
            id: self.source.id.clone(),
            version: self.version.clone(),
            published: self.published,
            fraction: self.fraction.clone(),
            root,
            executable,
            damaged: false,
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

#[cfg(test)]
#[path = "../../tests/unit/own_source.rs"]
mod own_source;
