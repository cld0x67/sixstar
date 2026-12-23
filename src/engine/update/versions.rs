//! Which larp and which Proton the start uses: what the list names, until the person said yes to
//! something newer, and the version before until the new one has started once.
//!
//! Each version is kept as the signed list that named it, so that the folder is trusted no more
//! than a host is: the list is checked again from the launcher's keys at every start.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::engine::list::{
    self, CardMaker, Component, Larp, List, Lists, MAX_LIST, Recompile, System,
};

const FILE: &str = "updates.json";
const TEMP_FILE: &str = "updates.json.tmp";
/// Four lists with every character escaped, and room for the rest.
const MAX_FILE: usize = 8 * MAX_LIST + 4096;
/// The launcher's own version, which a newer one in the list is offered against.
pub(super) const OWN_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(target_os = "linux")]
pub(super) const SYSTEM: System = System::Linux;
#[cfg(target_os = "windows")]
pub(super) const SYSTEM: System = System::Windows;
#[cfg(target_os = "macos")]
pub(super) const SYSTEM: System = System::MacOs;
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
compile_error!("the list names no release for this system");

/// What the person says yes to on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Larp,
    Proton,
}

/// What the next start uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    /// `None` when the list has no larp for this system and card maker, and no file that every
    /// maker on this system shares.
    pub larp: Option<Larp>,
    pub proton: Component,
    pub before: Before,
}

/// What the start used before the person said yes to something newer, kept until the newer one
/// has started once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Before {
    pub larp: Option<Larp>,
    pub proton: Option<Component>,
}

/// Something the person can get now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    Larp {
        from: String,
        to: String,
        shaders_compile_again: Recompile,
        test_build: bool,
        /// Bytes to download.
        size: u64,
    },
    Proton {
        from: String,
        to: String,
        size: u64,
    },
    /// A launcher newer than this one, for this system.
    Launcher {
        from: String,
        to: String,
        /// One sentence on what is new.
        news: String,
        size: u64,
    },
}

/// The person's yes could not be kept; nothing changed.
#[derive(Debug, thiserror::Error)]
#[error("cannot keep the versions in {}: {source}", path.display())]
pub struct NotSaved {
    pub path: PathBuf,
    pub source: io::Error,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Versions {
    checked_at: Option<SystemTime>,
    larp: Held,
    proton: Held,
    /// The folder could not keep the last [`Versions::take_back`], so what it holds still names a
    /// version that could not be fetched.
    unsaved: bool,
}

#[derive(Debug, Clone, Default)]
struct Held {
    /// What started last; `None` before the first start, when the list in use counts.
    in_use: Option<Pin>,
    /// What the person said yes to and has not started yet.
    trying: Option<Pin>,
}

#[derive(Debug, Clone)]
struct Pin {
    signed: Signed,
    list: List,
}

/// A list as [`Lists::current_signed`] gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Signed {
    list: String,
    signature: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    /// Seconds since 1970.
    checked_at: Option<u64>,
    larp: RecordHeld,
    proton: RecordHeld,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct RecordHeld {
    in_use: Option<Signed>,
    trying: Option<Signed>,
}

impl Versions {
    /// What the folder keeps. A version whose list does not pass the checks again is forgotten, and
    /// so is everything when the file cannot be read: the list in use counts in its place.
    pub(super) fn open(folder: &Path, lists: &Lists) -> Self {
        Self::on_disk(folder, lists).unwrap_or_default()
    }

    /// What the folder keeps now, where it keeps a record that can be read. Another launcher of the
    /// person's, such as `--play` beside the window, may have saved since this one read it.
    fn on_disk(folder: &Path, lists: &Lists) -> Option<Self> {
        let bytes = list::read_whole(&folder.join(FILE), MAX_FILE)
            .ok()
            .flatten()?;
        let record = serde_json::from_slice::<Record>(&bytes).ok()?;
        Some(Self::of(record, lists))
    }

    /// This launcher's versions with what the folder keeps now laid over them, so that a save keeps
    /// what another launcher saved meanwhile.
    fn fresh(&self, folder: &Path, lists: &Lists) -> Self {
        Self::on_disk(folder, lists).unwrap_or_else(|| self.clone())
    }

    /// Takes what the folder keeps now, but for what it could not keep of this launcher's.
    pub(super) fn catch_up(&mut self, folder: &Path, lists: &Lists) {
        if self.unsaved {
            return;
        }
        let mut fresh = self.fresh(folder, lists);
        fresh.checked_at = fresh.checked_at.max(self.checked_at);
        *self = fresh;
    }

    fn of(record: Record, lists: &Lists) -> Self {
        let pin = |signed: Option<Signed>| {
            let signed = signed?;
            let list = lists.read_earlier(&signed.list, &signed.signature).ok()?;
            Some(Pin { signed, list })
        };
        let held = |record: RecordHeld| Held {
            in_use: pin(record.in_use),
            trying: pin(record.trying),
        };
        Self {
            checked_at: record.checked_at.and_then(|seconds| {
                SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
            }),
            larp: held(record.larp),
            proton: held(record.proton),
            unsaved: false,
        }
    }

    pub(super) fn checked_at(&self) -> Option<SystemTime> {
        self.checked_at
    }

    /// Notes the end of a check over what the folder keeps now. When the folder cannot keep it, the
    /// time still counts until the launcher ends, and the next start asks again.
    pub(super) fn checked(&mut self, at: SystemTime, folder: &Path, lists: &Lists) {
        let mut fresh = self.fresh(folder, lists);
        fresh.checked_at = Some(fresh.checked_at.map_or(at, |before| before.max(at)));
        match fresh.save(folder) {
            Ok(()) => *self = fresh,
            Err(_unsaved) => self.checked_at = Some(at),
        }
    }

    pub(super) fn for_start(&self, current: &List, maker: Option<CardMaker>) -> Use {
        let larp = self.larp.starting().unwrap_or(current);
        let proton = self.proton.starting().unwrap_or(current);
        Use {
            larp: larp_in(larp, maker)
                .or_else(|| larp_in(current, maker))
                .cloned(),
            proton: proton.proton.clone(),
            before: Before {
                larp: self
                    .larp
                    .before()
                    .and_then(|before| larp_in(before, maker))
                    .cloned(),
                proton: self.proton.before().map(|before| before.proton.clone()),
            },
        }
    }

    /// A list older than the one a version was taken from offers nothing in its place.
    pub(super) fn offers(&self, current: &List, maker: Option<CardMaker>) -> Vec<Offer> {
        let older = |used: &&List| used.serial < current.serial;
        let mut offers = Vec::new();
        let used = self.larp.starting().filter(older);
        let used = used.and_then(|list| larp_in(list, maker));
        if let (Some(used), Some(new)) = (used, larp_in(current, maker))
            && used.version != new.version
        {
            offers.push(Offer::Larp {
                from: used.version.clone(),
                to: new.version.clone(),
                shaders_compile_again: new.shaders_compile_again,
                test_build: new.test_build,
                size: new.file.size,
            });
        }
        if let Some(used) = self.proton.starting().filter(older)
            && used.proton.version != current.proton.version
        {
            offers.push(Offer::Proton {
                from: used.proton.version.clone(),
                to: current.proton.version.clone(),
                size: current
                    .proton
                    .files
                    .iter()
                    .fold(0, |size, file| size.saturating_add(file.size)),
            });
        }
        let launcher = current.launcher.as_ref().and_then(|launcher| {
            let file = launcher.files.iter().find(|file| file.system == SYSTEM)?;
            is_newer(&launcher.version, OWN_VERSION).then_some((launcher, file))
        });
        if let Some((launcher, file)) = launcher {
            offers.push(Offer::Launcher {
                from: OWN_VERSION.to_owned(),
                to: launcher.version.clone(),
                news: launcher.news.clone(),
                size: file.file.size,
            });
        }
        offers
    }

    /// The version of a launcher newer than this one that the list has no file of for this system,
    /// which is therefore no offer.
    pub(super) fn launcher_without_file(current: &List) -> Option<String> {
        let launcher = current.launcher.as_ref()?;
        let has_file = launcher.files.iter().any(|file| file.system == SYSTEM);
        (!has_file && is_newer(&launcher.version, OWN_VERSION)).then(|| launcher.version.clone())
    }

    /// Keeps the person's yes over what the folder keeps now; one that cannot be kept changes
    /// nothing.
    pub(super) fn say_yes(
        &mut self,
        part: Part,
        lists: &Lists,
        folder: &Path,
    ) -> Result<(), NotSaved> {
        let mut fresh = self.fresh(folder, lists);
        fresh.held(part).trying = Some(current_pin(lists));
        fresh.save(folder)?;
        *self = fresh;
        Ok(())
    }

    /// Forgets each yes that has a version before it to go back to, over what the folder keeps
    /// now. One that cannot be kept still counts until the launcher ends, so that the version
    /// before starts next.
    pub(super) fn take_back(&mut self, lists: &Lists, folder: &Path) -> Result<(), NotSaved> {
        let mut fresh = self.fresh(folder, lists);
        let mut changed = false;
        for held in [&mut fresh.larp, &mut fresh.proton] {
            if held.in_use.is_some() {
                changed |= held.trying.take().is_some();
            }
        }
        let kept = if changed { fresh.save(folder) } else { Ok(()) };
        fresh.unsaved = kept.is_err();
        *self = fresh;
        kept
    }

    /// Keeps a start of `parts` over what the folder keeps now; one that cannot be kept changes
    /// nothing.
    pub(super) fn started(
        &mut self,
        lists: &Lists,
        folder: &Path,
        parts: &[Part],
    ) -> Result<(), NotSaved> {
        let mut fresh = self.fresh(folder, lists);
        for &part in parts {
            let held = fresh.held(part);
            if let Some(trying) = held.trying.take() {
                held.in_use = Some(trying);
            } else if held.in_use.is_none() {
                held.in_use = Some(current_pin(lists));
            }
        }
        fresh.save(folder)?;
        *self = fresh;
        Ok(())
    }

    fn held(&mut self, part: Part) -> &mut Held {
        match part {
            Part::Larp => &mut self.larp,
            Part::Proton => &mut self.proton,
        }
    }

    fn save(&self, folder: &Path) -> Result<(), NotSaved> {
        let held = |held: &Held| RecordHeld {
            in_use: held.in_use.as_ref().map(|pin| pin.signed.clone()),
            trying: held.trying.as_ref().map(|pin| pin.signed.clone()),
        };
        let record = Record {
            checked_at: self.checked_at.map(|at| {
                at.duration_since(SystemTime::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs())
            }),
            larp: held(&self.larp),
            proton: held(&self.proton),
        };
        let not_saved = |source| NotSaved {
            path: folder.join(FILE),
            source,
        };
        let bytes = serde_json::to_vec(&record).map_err(|error| not_saved(error.into()))?;
        if bytes.len() > MAX_FILE {
            return Err(not_saved(io::ErrorKind::FileTooLarge.into()));
        }
        list::write_whole(folder, FILE, TEMP_FILE, &bytes).map_err(not_saved)
    }
}

impl Held {
    /// The list whose version the next start uses, when it is not the list in use.
    fn starting(&self) -> Option<&List> {
        self.trying
            .as_ref()
            .or(self.in_use.as_ref())
            .map(|pin| &pin.list)
    }

    fn before(&self) -> Option<&List> {
        self.trying
            .as_ref()
            .and(self.in_use.as_ref())
            .map(|pin| &pin.list)
    }
}

fn current_pin(lists: &Lists) -> Pin {
    let (list, signature) = lists.current_signed();
    Pin {
        signed: Signed {
            list: list.to_owned(),
            signature: signature.to_owned(),
        },
        list: lists.current().clone(),
    }
}

fn larp_in(list: &List, maker: Option<CardMaker>) -> Option<&Larp> {
    Larp::for_card(&list.larp, SYSTEM, maker)
}

/// Whether `version` is a higher number than `own`, both of the form `1.2.3`; a version of another
/// form is never newer.
pub(super) fn is_newer(version: &str, own: &str) -> bool {
    let numbers = |version: &str| {
        version
            .split('.')
            .map(|number| {
                let digits = number.bytes().all(|digit| digit.is_ascii_digit());
                digits.then(|| number.parse::<u64>().ok()).flatten()
            })
            .collect::<Option<Vec<u64>>>()
    };
    match (numbers(version), numbers(own)) {
        (Some(version), Some(own)) => version > own,
        _ => false,
    }
}
