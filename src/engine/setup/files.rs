//! What the start needs, read from the signed list: one mapping for every caller that gets a start
//! ready or checks that it is.

use std::path::{Path, PathBuf};

use crate::engine::builds;
use crate::engine::fetch::{self, Package, Sha256};
use crate::engine::hardware::Card;
use crate::engine::list::{self, CardMaker, Component, List, Overrides, System};
use crate::engine::state::{self, SourcePart, Sources};
use crate::engine::update::{Before, Updates, Use};

use super::{Files, Proton, SetupError, runtime};

/// The space a version takes unpacked, per byte of its download: the list names only the download.
/// Of the first list's archives umu's runtime unpacks the most, to 4.2 times its download
/// (measured 2026-12-14: 175324116 B as `tar.xz`, 732246016 B on disk).
const UNPACKED_PER_DOWNLOADED: u64 = 5;
/// The Windows SDK's cabinet that holds Microsoft's shader compiler, and the compiler in it: the
/// list names the cabinet alone.
const CABINET_SHA256: &str = "d951f1eefc051643ed28a0ba8bee804097bb9d6e7ee309d5c1be04f8272c0486";
const COMPILER_MEMBER: &str = "fil3585cb2ea5db13cc0838f8d06b5c9679";
const COMPILER_NAME: &str = "d3dcompiler_47.dll";
const COMPILER_SIZE: u64 = 4_753_904;
const COMPILER_SHA256: &str = "3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914";

impl Files {
    /// What [`super::prepare`] brings for the next start: the larp for `card` and the Proton that
    /// `updates` keeps for it, or the Proton the person installed where `proton` names one, and
    /// everything else from the list in use. The person's addresses for each part come before the
    /// list's own. umu's runtime is umu's second file, under umu's version; of Microsoft's cabinet
    /// the shader compiler is taken out, which is checked on its own.
    ///
    /// Reads no file and asks no host. `proton` is taken as it is: a caller that holds the person's
    /// settings asks [`Self::for_start_official`] or [`Self::for_start_chosen`], which ask the
    /// Proton list first.
    ///
    /// # Errors
    ///
    /// [`FilesError`] when the list names nothing this launcher can take for a part, or `proton` is
    /// a choice only a newer launcher knows.
    pub(in crate::engine) fn for_start(
        updates: &Updates,
        card: Option<&Card>,
        proton: &state::Proton,
        sources: &Sources,
    ) -> Result<Self, FilesError> {
        updates.with_start(card.and_then(CardMaker::of), |list, kept| {
            Self::from_list(list, &kept, proton, sources)
        })
    }

    /// What a start with `settings` needs with larp's official release, whatever build is chosen:
    /// the Proton the lists let it use, and the person's addresses before the list's own.
    ///
    /// # Errors
    ///
    /// [`FilesError`] when the list names nothing this launcher can take for a part, or the
    /// settings name a Proton choice only a newer launcher knows.
    pub fn for_start_official(
        updates: &Updates,
        card: Option<&Card>,
        settings: &state::Settings,
    ) -> Result<Self, FilesError> {
        let proton = SavedProton::of(settings).for_start(settings);
        let mut files = Self::for_start(updates, card, &proton, &settings.sources)?;
        files.overrides = Overrides::of(settings);
        Ok(files)
    }

    /// The official start or the confirmed build the current list offers for this card. The
    /// person's addresses reach the official packages alone: a build comes from its maker's
    /// release.
    ///
    /// # Errors
    ///
    /// [`FilesError`] if the official parts or the selected installation are unavailable.
    pub fn for_start_chosen(
        updates: &Updates,
        card: Option<&Card>,
        settings: &state::Settings,
        data_folder: &Path,
    ) -> Result<Self, FilesError> {
        Self::for_start_official(updates, card, settings)?.choose_build(
            updates,
            data_folder,
            card,
            settings,
        )
    }

    /// The files the start used before a yes the person has not started yet: `None` while no yes
    /// waits with a version before it.
    ///
    /// # Errors
    ///
    /// [`FilesError`] if that version cannot be put together for the card.
    pub fn for_start_before(
        updates: &Updates,
        card: Option<&Card>,
        settings: &state::Settings,
        data_folder: &Path,
    ) -> Option<Result<Self, FilesError>> {
        let proton = SavedProton::of(settings).for_start(settings);
        let older = updates.with_start(card.and_then(CardMaker::of), |list, kept| {
            let Use {
                larp,
                proton: kept_proton,
                before,
            } = kept;
            if before.larp.is_none() && before.proton.is_none() {
                return None;
            }
            let older = Use {
                larp: before.larp.or(larp),
                proton: before.proton.unwrap_or(kept_proton),
                before: Before::default(),
            };
            Some(Self::from_list(list, &older, &proton, &settings.sources))
        });
        older.map(|files| {
            let mut files = files?;
            files.overrides = Overrides::of(settings);
            files.choose_build(updates, data_folder, card, settings)
        })
    }

    /// Puts only the chosen source's installation in larp's place. Reads no network.
    ///
    /// # Errors
    ///
    /// [`FilesError::BuildNotForSystem`] if the list keeps the choice for other systems,
    /// [`FilesError::BuildNotForCard`] if the list keeps the choice for other cards,
    /// [`FilesError::BuildNotInstalled`] if it is unavailable or unconfirmed,
    /// [`FilesError::BuildBlocked`] if the list calls it malware,
    /// [`FilesError::BuildBroken`] if the list calls it broken and the person has not agreed.
    pub fn choose_build(
        mut self,
        updates: &Updates,
        data_folder: &Path,
        card: Option<&Card>,
        settings: &state::Settings,
    ) -> Result<Self, FilesError> {
        match builds::chosen(updates, data_folder, card, settings) {
            Ok(build) => {
                self.build = build;
                Ok(self)
            }
            Err(builds::ChoiceError::NotInstalled { id, name }) => {
                Err(FilesError::BuildNotInstalled { id, name })
            }
            Err(builds::ChoiceError::Incomplete { name }) => {
                Err(FilesError::BuildIncomplete { name })
            }
            Err(builds::ChoiceError::NotConfirmed { name }) => {
                Err(FilesError::BuildNotConfirmed { name })
            }
            Err(builds::ChoiceError::NotForSystem { name, systems }) => {
                Err(FilesError::BuildNotForSystem { name, systems })
            }
            Err(builds::ChoiceError::NotForCard { name, cards }) => {
                Err(FilesError::BuildNotForCard { name, cards })
            }
            Err(builds::ChoiceError::Blocked { name, text }) => {
                Err(FilesError::BuildBlocked { name, text })
            }
            Err(builds::ChoiceError::Broken { name, text }) => {
                Err(FilesError::BuildBroken { name, text })
            }
        }
    }

    /// The files of `list` with the larp and the Proton of `kept`.
    pub(super) fn from_list(
        list: &List,
        kept: &Use,
        proton: &state::Proton,
        sources: &Sources,
    ) -> Result<Self, FilesError> {
        let larp = kept.larp.as_ref().ok_or_else(|| {
            if list.larp.iter().any(|larp| larp.system == System::Linux) {
                FilesError::NoLarpForCard
            } else {
                FilesError::NoLarpForLinux
            }
        })?;
        let [umu, runtime, ..] = list.umu.files.as_slice() else {
            return Err(FilesError::NoRuntime);
        };
        let proton = match proton {
            state::Proton::Tested { .. } => Proton::Download(package(
                "proton",
                &kept.proton.version,
                first(&kept.proton)?,
                SourcePart::Proton,
                sources,
            )?),
            state::Proton::Installed { path, .. } => Proton::Installed(path.clone()),
            state::Proton::Unknown { kind, .. } => {
                return Err(FilesError::UnknownProton { kind: kind.clone() });
            }
        };
        Ok(Self {
            larp: package("larp", &larp.version, &larp.file, SourcePart::Larp, sources)?,
            build: None,
            proton,
            umu: package("umu", &list.umu.version, umu, SourcePart::Umu, sources)?,
            sdl3: package(
                "sdl3",
                &list.sdl3.version,
                first(&list.sdl3)?,
                SourcePart::Sdl3,
                sources,
            )?,
            shader_compiler: shader_compiler(&list.d3dcompiler, sources)?,
            runtime: package(
                "runtime",
                &list.umu.version,
                runtime,
                SourcePart::Runtime,
                sources,
            )?,
            overrides: Overrides::strict(),
        })
    }
}

/// The Proton list's answer for the Proton the settings name: which one the start, the reset and
/// winecfg use, and what a start says of it.
#[derive(Debug)]
pub(crate) enum SavedProton {
    /// The one the settings name. A Proton that cannot be read is kept as it was too: its own
    /// error stops the start.
    Kept,
    /// An installed one the list refuses, tried as it is with the lists off.
    LetThrough(PathBuf),
    /// An installed one the list refuses, for this reason: the tested one takes its place.
    LeftOut { path: PathBuf, why: SetupError },
}

impl SavedProton {
    pub(crate) fn of(settings: &state::Settings) -> Self {
        let state::Proton::Installed { path, .. } = &settings.proton else {
            return Self::Kept;
        };
        match runtime::required(path, Overrides::strict()) {
            Err(why @ SetupError::OtherRuntime { .. }) => {
                let path = path.clone();
                if Overrides::of(settings).lists_off() {
                    Self::LetThrough(path)
                } else {
                    Self::LeftOut { path, why }
                }
            }
            Ok(_) | Err(_) => Self::Kept,
        }
    }

    fn for_start(&self, settings: &state::Settings) -> state::Proton {
        match self {
            Self::Kept | Self::LetThrough(_) => settings.proton.clone(),
            Self::LeftOut { .. } => state::Proton::tested(),
        }
    }
}

/// Which cards the list keeps a build for, where the computer's is none of them.
pub use crate::engine::builds::OtherCards;

/// Why the list in use, or the build chosen in its place, cannot give the start what it needs.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FilesError {
    /// `name` is the build's name where the list in use still names it.
    #[error(
        "the build {} chosen to start is not installed",
        name.as_deref().unwrap_or(id.as_str())
    )]
    BuildNotInstalled { id: String, name: Option<String> },
    /// `name` is the build's name: a file its version's record names is missing or of another
    /// size, so the start needs a fresh install.
    #[error("the build {name} has files missing or changed; install it again")]
    BuildIncomplete { name: String },
    /// `name` is the own build's one-line form: the person has not confirmed it yet.
    #[error("{name} isn't confirmed yet. Confirm it on Builds.")]
    BuildNotConfirmed { name: String },
    /// `systems` are the ones the list names for the build, in its order.
    #[error("the build {name} chosen to start is made for another system")]
    BuildNotForSystem { name: String, systems: Vec<System> },
    #[error("the build {name} chosen to start is not for this computer's graphics card")]
    BuildNotForCard { name: String, cards: OtherCards },
    /// The list calls the build, or its installed version, malware; `text` is its sentence.
    // PLACEHOLDER(copy)
    #[error("{name} is blocked: {text}")]
    BuildBlocked { name: String, text: String },
    /// The list calls the installed version broken, and the person has not agreed to play it.
    // PLACEHOLDER(copy)
    #[error("{text} To play {name} anyway, press Play in SixStar's window.")]
    BuildBroken { name: String, text: String },
    #[error("the signed list names no larp for Linux")]
    NoLarpForLinux,
    /// The list's larps for Linux differ by card maker, and none is for this card's.
    #[error("the signed list names no larp for this graphics card")]
    NoLarpForCard,
    #[error("the signed list names no runtime for umu")]
    NoRuntime,
    #[error("the signed list names no file of version {version}")]
    NoFile { version: String },
    #[error(
        "the signed list gives {name} {version} as a single file, where this launcher needs an \
         archive"
    )]
    NotArchive { name: String, version: String },
    #[error(
        "the signed list names a file for the shader compiler {version} that this launcher cannot \
         take the compiler out of"
    )]
    OtherCabinet { version: String },
    /// The settings name a kind of Proton choice that only a newer launcher knows.
    #[error(
        "the Proton chosen in SixStar's window is of a kind this version does not know ({kind:?}): \
         choose it again there"
    )]
    UnknownProton { kind: String },
}

fn first(component: &Component) -> Result<&list::File, FilesError> {
    component.files.first().ok_or_else(|| FilesError::NoFile {
        version: component.version.clone(),
    })
}

/// An archive of the list as [`fetch`] takes it.
fn package(
    name: &str,
    version: &str,
    file: &list::File,
    part: SourcePart,
    sources: &Sources,
) -> Result<Package, FilesError> {
    let kind = match file.kind {
        list::Kind::Zip => fetch::Kind::Zip,
        list::Kind::Tar => fetch::Kind::Tar,
        list::Kind::TarGz => fetch::Kind::TarGz,
        list::Kind::TarXz => fetch::Kind::TarXz,
        list::Kind::TarZst => fetch::Kind::TarZst,
        list::Kind::Plain => {
            return Err(FilesError::NotArchive {
                name: name.to_owned(),
                version: version.to_owned(),
            });
        }
    };
    Ok(Package {
        name: name.to_owned(),
        version: version.to_owned(),
        addresses: addresses(file, part, sources),
        size: file.size,
        sha256: Sha256::from(file.sha256),
        kind,
        unpacked_size: file.size.saturating_mul(UNPACKED_PER_DOWNLOADED),
    })
}

/// The shader compiler out of the one cabinet whose member this launcher knows.
fn shader_compiler(component: &Component, sources: &Sources) -> Result<Package, FilesError> {
    let file = first(component)?;
    let sha256 = Sha256::from(file.sha256);
    if file.kind != list::Kind::Plain || sha256.to_string() != CABINET_SHA256 {
        return Err(FilesError::OtherCabinet {
            version: component.version.clone(),
        });
    }
    let compiler_sha256 = COMPILER_SHA256
        .parse()
        .expect("the compiler's SHA-256 is a hand-checked literal");
    Ok(Package {
        name: "d3dcompiler".to_owned(),
        version: component.version.clone(),
        addresses: addresses(file, SourcePart::D3dCompiler, sources),
        size: file.size,
        sha256,
        kind: fetch::Kind::CabinetMember {
            member: COMPILER_MEMBER.to_owned(),
            name: COMPILER_NAME.to_owned(),
            size: COMPILER_SIZE,
            sha256: compiler_sha256,
        },
        unpacked_size: COMPILER_SIZE,
    })
}

/// The person's addresses for `part`, in order, before the list's own.
fn addresses(file: &list::File, part: SourcePart, sources: &Sources) -> Vec<String> {
    let mut addresses: Vec<String> = sources.valid_addresses(part).map(str::to_owned).collect();
    addresses.extend(file.addresses.iter().cloned());
    addresses
}
