//! What the start needs, read from the signed list: one mapping for every caller that gets a start
//! ready or checks that it is.

use std::path::Path;

use crate::engine::builds;
use crate::engine::fetch::{self, Package, Sha256};
use crate::engine::hardware::Card;
use crate::engine::list::{self, CardMaker, Component, List, System};
use crate::engine::state;
use crate::engine::update::{Updates, Use};

use super::{Files, Proton};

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
    /// everything else from the list in use. umu's runtime is umu's second file, under umu's
    /// version; of Microsoft's cabinet the shader compiler is taken out, which is checked on its
    /// own.
    ///
    /// Reads no file and asks no host.
    ///
    /// # Errors
    ///
    /// [`FilesError`] when the list names nothing this launcher can take for a part, or `proton` is
    /// a choice only a newer launcher knows.
    pub fn for_start(
        updates: &Updates,
        card: Option<&Card>,
        proton: &state::Proton,
    ) -> Result<Self, FilesError> {
        updates.with_start(card.and_then(CardMaker::of), |list, kept| {
            Self::from_list(list, &kept, proton)
        })
    }

    /// What [`super::prepare`] brings for a start that may start a build of its own: larp's
    /// official release for `card` and `proton`, or the build `build` names in larp's place, as
    /// the list in use names it and as it is installed in `data_folder`. Reads the build's record
    /// there, and asks no host.
    ///
    /// # Errors
    ///
    /// [`FilesError::BuildNotInstalled`] where `build` names a build the list in use names no more
    /// or whose version in use is not whole: the start never falls back to another build; every
    /// error [`Files::for_start`] gives also comes through.
    pub fn for_start_chosen(
        updates: &Updates,
        card: Option<&Card>,
        proton: &state::Proton,
        data_folder: &Path,
        build: Option<&str>,
    ) -> Result<Self, FilesError> {
        Self::for_start(updates, card, proton)?.choose_build(updates, data_folder, build)
    }

    /// Puts the build of this id in larp's place, as the list in use names it and as it is
    /// installed in `data_folder`; `None` keeps larp's official release. Reads the build's record
    /// there, and asks no host.
    ///
    /// # Errors
    ///
    /// [`FilesError::BuildNotInstalled`] where the list names no such build or its version in use
    /// is not whole: the start never falls back to another build.
    pub fn choose_build(
        mut self,
        updates: &Updates,
        data_folder: &Path,
        id: Option<&str>,
    ) -> Result<Self, FilesError> {
        let Some(id) = id else {
            return Ok(self);
        };
        let listed = updates.with_lists(|lists| {
            lists
                .current()
                .builds
                .iter()
                .find(|build| build.id == id)
                .cloned()
        });
        match listed
            .as_ref()
            .and_then(|build| builds::installed(data_folder, build))
        {
            Some(installed) => {
                self.build = Some(installed);
                Ok(self)
            }
            None => Err(FilesError::BuildNotInstalled {
                id: id.to_owned(),
                name: listed.map(|build| build.name),
            }),
        }
    }

    /// The files of `list` with the larp and the Proton of `kept`.
    pub(super) fn from_list(
        list: &List,
        kept: &Use,
        proton: &state::Proton,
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
            )?),
            state::Proton::Installed { path, .. } => Proton::Installed(path.clone()),
            state::Proton::Unknown { kind, .. } => {
                return Err(FilesError::UnknownProton { kind: kind.clone() });
            }
        };
        Ok(Self {
            larp: package("larp", &larp.version, &larp.file)?,
            build: None,
            proton,
            umu: package("umu", &list.umu.version, umu)?,
            sdl3: package("sdl3", &list.sdl3.version, first(&list.sdl3)?)?,
            shader_compiler: shader_compiler(&list.d3dcompiler)?,
            runtime: package("runtime", &list.umu.version, runtime)?,
        })
    }
}

/// Why the list in use, or the build chosen in its place, cannot give the start what it needs.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FilesError {
    /// `name` is the build's name where the list in use still names it.
    #[error(
        "the build {} chosen to start is not installed",
        name.as_deref().unwrap_or(id.as_str())
    )]
    BuildNotInstalled { id: String, name: Option<String> },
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
fn package(name: &str, version: &str, file: &list::File) -> Result<Package, FilesError> {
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
        addresses: file.addresses.clone(),
        size: file.size,
        sha256: Sha256::from(file.sha256),
        kind,
        unpacked_size: file.size.saturating_mul(UNPACKED_PER_DOWNLOADED),
    })
}

/// The shader compiler out of the one cabinet whose member this launcher knows.
fn shader_compiler(component: &Component) -> Result<Package, FilesError> {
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
        addresses: file.addresses.clone(),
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
