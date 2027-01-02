//! What a list says, read into values that hold nothing unchecked.
//!
//! The signature says who wrote a list, this module says what a list may say. An entry that breaks
//! a rule is left out alone with its reason. Only what no setup can do without (the version that
//! counts, Proton, umu, the two libraries, one larp) refuses the whole list, because the last one
//! still works; so does a sort with more entries than reading is worth.

use std::collections::{BTreeMap, HashSet};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::{Duration, SystemTime};

use flate2::bufread::MultiGzDecoder;
use lzma_rust2::XzReader;
use minisign_verify::PublicKey;
use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::Value;
use serde_json::value::RawValue;

use super::Refused;
use super::setting::{Rules, Setting};
use crate::engine::builds::{repository_link, same_repository};
use crate::engine::fetch::is_plain_name;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::fetch::unpack::{device_name, folded};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::hardware::{Card, Maker};

/// The only format this launcher reads.
const FORMAT: u64 = 1;
/// Past this many entries of one sort, reading them costs more memory than any real list is worth.
const MAX_ENTRIES: usize = 256;
/// The curated mods alone may be this many: a large harvest is one list.
const MAX_MODS: usize = 1024;
/// Of more entries of `dropped`, the first this many count.
const MAX_DROPPED: usize = 500;
const MAX_GROUP: usize = 24;
const MAX_MAKER: usize = 40;
const MAX_ADDRESS: usize = 2048;
/// A mod's file lies at its maker's host and a mirror or two.
const MAX_ADDRESSES: usize = 16;
/// For a whole path inside a mod's file or a build's release: the longest single name most file
/// systems take.
const MAX_PATH: usize = 255;
const MAX_FILE: u64 = 10_000_000_000;
const MAX_NAME: usize = 64;
const MAX_SENTENCE: usize = 300;
/// How much of a foreign text an error repeats.
const EXCERPT: usize = 120;

/// One accepted list.
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    /// Grows with every list.
    pub serial: u64,
    pub date: Date,
    /// The day after which updates may be missing.
    pub stale_after: Date,
    /// `None` when the entry was left out.
    pub launcher: Option<Launcher>,
    /// At least one, and at most one for a system and card maker.
    pub larp: Vec<Larp>,
    pub proton: Component,
    pub umu: Component,
    pub sdl3: Component,
    pub d3dcompiler: Component,
    pub direct3d: Option<Component>,
    pub presets: Vec<Preset>,
    pub fixes: Vec<Fix>,
    /// Empty in a list written before builds were offered.
    pub builds: Vec<Build>,
    /// Builds the list names that this launcher cannot start yet; empty in a list without them.
    pub soon: Vec<Soon>,
    /// The files mods load through; empty in a list written before helpers were offered.
    pub helpers: Vec<Helper>,
    /// The curated mods; empty in a list written before mods were offered.
    pub mods: Vec<Mod>,
    /// The builds and mods the list calls bad or gone; empty in a list written before it could.
    pub dropped: Vec<Dropped>,
    /// Official list hosts; empty in a list written before hosts were named.
    pub hosts: Vec<String>,
    /// Every entry, and every part of a [`Dropped`] one, that is missing above, and why.
    pub left_out: Vec<LeftOut>,
    next_key: Option<Key>,
}

/// A public key with the text a list or the program names it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Key {
    pub(super) public: PublicKey,
    pub(super) text: String,
}

impl List {
    /// Whether the day the list was good for is over. The list stays in use either way: the
    /// computer's clock may be the one that is wrong.
    pub fn is_stale(&self, now: SystemTime) -> bool {
        let today = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| {
                since.as_secs() / Duration::from_hours(24).as_secs()
            });
        today > self.stale_after.days()
    }

    /// The key that signs from the next list on, when the list names one.
    pub(super) fn next_key(&self) -> Option<&Key> {
        self.next_key.as_ref()
    }

    pub(super) fn read(text: &str) -> Result<Self, Refused> {
        // Alone first: a newer format may share no other field.
        let RawFormat { format } = whole(text)?;
        match format {
            FORMAT => {}
            0 => {
                return Err(Refused::Unreadable {
                    detail: "there is no format 0".to_owned(),
                });
            }
            format => return Err(Refused::NewerFormat { format }),
        }
        let raw: RawList<'_> = whole(text)?;
        let next_key = match raw.next_key.as_str() {
            "" => None,
            key => Some(public_key("next_key", key)?),
        };
        if let Some(bad) = raw.hosts.iter().find(|host| !is_host_base(host.as_str())) {
            return Err(Refused::Broken {
                part: "hosts",
                why: Fault::Host(excerpt(bad)),
            });
        }
        let mut left_out = Vec::new();
        let larp = entries(
            "larp",
            &raw.larp,
            MAX_ENTRIES,
            &mut left_out,
            larp,
            |old, new| (old.system, old.maker) == (new.system, new.maker),
        )
        .and_then(|larp| {
            if larp.is_empty() {
                Err(Fault::NoEntry)
            } else {
                Ok(larp)
            }
        })
        .map_err(|why| Refused::Broken { part: "larp", why })?;
        let mut files = Vec::new();
        let launcher = match launcher(raw.launcher.get(), &mut files) {
            Ok(launcher) => Some(launcher),
            Err(why) => {
                left_out.push(LeftOut {
                    part: "launcher",
                    place: None,
                    id: None,
                    why,
                });
                None
            }
        };
        left_out.append(&mut files);
        let presets = entries(
            "preset",
            &raw.presets,
            MAX_ENTRIES,
            &mut left_out,
            preset,
            |old, new| old.id == new.id,
        )
        .map_err(|why| Refused::Broken {
            part: "preset",
            why,
        })?;
        let fixes = entries(
            "fix",
            &raw.fixes,
            MAX_ENTRIES,
            &mut left_out,
            fix,
            |old, new| old.id == new.id,
        )
        .map_err(|why| Refused::Broken { part: "fix", why })?;
        let offered = entries(
            "build",
            &raw.builds,
            MAX_ENTRIES,
            &mut left_out,
            offered,
            |old, new| old.id() == new.id(),
        )
        .map_err(|why| Refused::Broken { part: "build", why })?;
        let (builds, unknown) = sorted_by_engine(offered);
        let mut soon = entries(
            "soon",
            &raw.soon,
            MAX_ENTRIES,
            &mut left_out,
            soon,
            |old, new| old.id == new.id,
        )
        .map_err(|why| Refused::Broken { part: "soon", why })?;
        // A list names a build there too for the launchers that leave its entry out.
        soon.retain(|old| unknown.iter().all(|new| new.id != old.id));
        soon.extend(unknown);
        let helpers = entries(
            "helper",
            &raw.helpers,
            MAX_ENTRIES,
            &mut left_out,
            helper,
            |old, new| old.id == new.id,
        )
        .map_err(|why| Refused::Broken {
            part: "helper",
            why,
        })?;
        let mods = entries(
            "mod",
            &raw.mods,
            MAX_MODS,
            &mut left_out,
            |entry| curated(entry, &helpers),
            |old, new| old.id == new.id,
        )
        .map_err(|why| Refused::Broken { part: "mod", why })?;
        let direct3d = raw
            .direct3d
            .and_then(|entry| component("direct3d", entry).ok());
        let dropped = dropped(raw.dropped, &mut left_out);
        Ok(Self {
            serial: raw.serial,
            date: raw.date,
            stale_after: raw.stale_after,
            launcher,
            larp,
            proton: component("proton", raw.proton)?,
            umu: component("umu", raw.umu)?,
            sdl3: component("sdl3", raw.sdl3)?,
            d3dcompiler: component("d3dcompiler", raw.d3dcompiler)?,
            direct3d,
            presets,
            fixes,
            builds,
            soon,
            helpers,
            mods,
            dropped,
            hosts: raw.hosts,
            left_out,
            next_key,
        })
    }

    /// The strictest entry that hits `version` of the build `id` of `repository`, the first of
    /// several alike; without a version only an entry for every version hits.
    pub(crate) fn dropped_build(
        &self,
        id: &str,
        repository: Option<&str>,
        version: Option<&str>,
    ) -> Option<&Dropped> {
        let repository = repository.and_then(repository_link);
        self.dropped
            .iter()
            .filter(|entry| {
                let same = match (&entry.repository, &repository) {
                    (Some(entry), Some(build)) => same_repository(entry, build),
                    (None, _) | (_, None) => false,
                };
                entry.kind == DroppedKind::Build
                    && (entry.id == id || same)
                    && (entry.versions.is_empty()
                        || version.is_some_and(|version| {
                            entry.versions.iter().any(|named| named == version)
                        }))
            })
            .min_by_key(|entry| entry.reason)
    }

    /// The strictest entry about the mod `id`, the first of several alike.
    pub(crate) fn dropped_mod(&self, id: &str) -> Option<&Dropped> {
        self.dropped
            .iter()
            .filter(|entry| entry.kind == DroppedKind::Mod && entry.id == id)
            .min_by_key(|entry| entry.reason)
    }
}

/// A day of the calendar, without a time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl Date {
    /// Days since 1970-01-01, after the `days_from_civil` algorithm: the year starts in March, so
    /// that the leap day is its last. A day before 1970 has no such number.
    pub(crate) fn days(self) -> u64 {
        let (month, day) = (u64::from(self.month), u64::from(self.day));
        let year = u64::from(self.year) - u64::from(month <= 2);
        let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        year * 365 + year / 4 - year / 100 + year / 400 + day_of_year - 719_468
    }
}

impl TryFrom<String> for Date {
    type Error = Fault;

    fn try_from(text: String) -> Result<Self, Fault> {
        date(&text).ok_or_else(|| Fault::Date(excerpt(&text)))
    }
}

fn date(text: &str) -> Option<Date> {
    let &[y1, y2, y3, y4, b'-', m1, m2, b'-', d1, d2] = text.as_bytes() else {
        return None;
    };
    let number = |digits: &[u8]| {
        digits.iter().try_fold(0_u16, |number, digit| {
            let digit = digit.is_ascii_digit().then(|| digit - b'0')?;
            Some(number * 10 + u16::from(digit))
        })
    };
    let (year, month, day) = (
        number(&[y1, y2, y3, y4])?,
        number(&[m1, m2])?,
        number(&[d1, d2])?,
    );
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        1..=12 => 31,
        _ => return None,
    };
    if year < 1970 || !(1..=days).contains(&day) {
        return None;
    }
    Some(Date {
        year,
        month: u8::try_from(month).ok()?,
        day: u8::try_from(day).ok()?,
    })
}

/// The newest launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    pub version: String,
    /// One sentence on what is new.
    pub news: String,
    /// At most one for a system.
    pub files: Vec<LauncherFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherFile {
    pub system: System,
    pub file: File,
}

/// The larp release for one system and card maker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Larp {
    pub system: System,
    pub maker: CardMaker,
    pub version: String,
    pub file: File,
    /// What larp says about shaders that were compiled with the release before.
    pub shaders_compile_again: Recompile,
    /// Whether larp calls the release a test build.
    pub test_build: bool,
}

impl Larp {
    /// The release in `larps` for the system and the card's maker, or, where the list gives every
    /// maker on the system the same file, that one, also for a card of another or unknown maker.
    pub fn for_card(larps: &[Self], system: System, maker: Option<CardMaker>) -> Option<&Self> {
        let mut on_system = larps.iter().filter(|larp| larp.system == system);
        if let Some(larp) = on_system.clone().find(|larp| Some(larp.maker) == maker) {
            return Some(larp);
        }
        let first = on_system.next()?;
        on_system
            .all(|larp| larp.file == first.file)
            .then_some(first)
    }
}

/// A program or library larp needs, in one version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    pub version: String,
    /// At least one.
    pub files: Vec<File>,
}

/// One download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// HTTPS addresses in the order to try them, at least one.
    pub addresses: Vec<String>,
    /// In bytes.
    pub size: u64,
    pub sha256: [u8; 32],
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Kind {
    #[serde(rename = "plain")]
    Plain,
    #[serde(rename = "zip")]
    Zip,
    #[serde(rename = "tar")]
    Tar,
    #[serde(rename = "tar.gz")]
    TarGz,
    #[serde(rename = "tar.xz")]
    TarXz,
    #[serde(rename = "tar.zst")]
    TarZst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum System {
    Linux,
    Windows,
    MacOs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardMaker {
    Amd,
    Nvidia,
    Intel,
    Apple,
}

#[cfg(any(target_os = "linux", windows))]
impl CardMaker {
    /// The maker of the computer's card as a list names it; `None` for one no list names.
    pub fn of(card: &Card) -> Option<Self> {
        match card.maker {
            Maker::Amd => Some(Self::Amd),
            Maker::Nvidia => Some(Self::Nvidia),
            Maker::Intel => Some(Self::Intel),
            Maker::Other => None,
        }
    }
}

/// How many of the compiled shaders are compiled again after an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Recompile {
    None,
    Partial,
    Full,
}

/// A named set of settings for cards of one size.
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub id: String,
    pub name: String,
    /// The line under the name.
    pub line: String,
    /// The least video memory it is for, in MiB.
    pub memory_from: u32,
    /// The video memory it is no longer for, in MiB; `None` has no upper end.
    pub memory_to: Option<u32>,
    /// The least RAM it is for, in MiB.
    pub ram_from: u32,
    /// The least processor cores it is for.
    pub cores_from: u32,
    /// What the game uses at each output size the preset names; at most one for a size.
    pub needs: Vec<Need>,
    /// Of several choices with one name, the first whose `when` fits the computer counts.
    pub settings: Vec<Choice>,
    pub measured: Vec<Measurement>,
}

/// What the game uses at one output size, measured on a computer of ours.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Need {
    /// The output size, as the preset's `LARP_RESOLUTION` names it.
    pub output: Size,
    /// The card's video memory the game needs there, in MiB.
    pub video_memory: u32,
    /// Where the figure comes from: the round it was measured in and its record.
    pub source: String,
}

/// One setting of a preset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub setting: Setting,
    pub source: Source,
    pub when: When,
}

/// Who says that a setting is right for a preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Larp,
    Measured,
}

/// The computers a choice is for: all that is given has to fit, and nothing given fits all. A
/// condition this launcher does not know leaves the entry out, because without it the choice would
/// count on computers it is not for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct When {
    pub maker: Option<CardMaker>,
    /// The card's family is one of these; empty means any. A family nobody knows fits no card.
    pub families: Vec<String>,
    /// The least video memory, in MiB.
    pub memory_from: Option<u32>,
    /// The display is at least this large and has the same shape.
    pub display_from: Option<Size>,
}

/// Width and height in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// What a preset did on a computer of ours.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measurement {
    /// Average frames a second, without generated ones.
    pub frames: f64,
    /// The lowest frames a second.
    pub lowest: f64,
    /// In MiB.
    pub video_memory: u32,
    /// In MiB.
    pub ram: u32,
    /// In percent of the whole processor.
    pub processor_load: f64,
    pub machine: String,
    /// The card it ran on.
    pub card: String,
    /// The name of the run.
    pub run: String,
}

/// A known crash and what ends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub id: String,
    pub crash: Crash,
    /// The cause in one sentence.
    pub cause: String,
    pub remedy: Remedy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Remedy {
    /// The launcher can change this one setting.
    Setting(Setting),
    /// One sentence on what the person can do; the launcher can do nothing.
    Step(String),
}

/// What a crash looks like: all that is given has to fit. At least one exit code or piece of log
/// text is given. A condition this launcher does not know leaves the fix out, as in [`When`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Crash {
    /// The game ended with one of these, as a signed number; empty means any.
    #[serde(default)]
    pub exit_codes: Vec<i32>,
    /// Every one of these appears in the log.
    #[serde(default)]
    pub log: Vec<String>,
    /// None of these appears in the log.
    #[serde(default)]
    pub log_without: Vec<String>,
    pub system: Option<System>,
    pub maker: Option<CardMaker>,
    /// A piece of the card's name.
    pub card: Option<String>,
    /// The most video memory it holds for, itself included, in MiB.
    pub memory_most: Option<u32>,
    /// larp is one of these versions; empty means any.
    #[serde(default)]
    pub larp: Vec<String>,
}

/// The kind of program a build is, which decides what a start gives it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Engine {
    /// larp, or a program made from it.
    #[default]
    Larp,
    /// VIctory, which makes the game's own program out of the person's copy.
    Victory,
}

impl Engine {
    /// The engine a list or a record names so; `None` for one only a newer launcher knows.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "larp" => Some(Self::Larp),
            "victory" => Some(Self::Victory),
            _ => None,
        }
    }

    /// As a list names it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Larp => "larp",
            Self::Victory => "victory",
        }
    }
}

/// A build offered beside larp's official release. Its maker's newest release decides its files,
/// so the list pins no size or SHA-256 for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    pub id: String,
    pub name: String,
    /// The line under the name.
    pub line: String,
    /// The repository whose newest release gives the build, as `https://<host>/<owner>/<name>`.
    pub repository: String,
    /// The program the build starts, as a path inside its release with `/` between its parts
    /// (`bin/start.exe`): relative, without `.` or `..`, and no character Windows refuses in a file
    /// name.
    pub executable: String,
    /// Only stable releases whose tags start with this literal belong to this series.
    pub tag_prefix: Option<String>,
    /// Only releases whose tags end with this literal belong to this series.
    pub tag_suffix: Option<String>,
    /// The ends of the tags that belong to other builds of the same repository.
    pub other_suffixes: Vec<String>,
    /// Exact package name, with at most one `{tag}` for the selected release's tag, or `{version}`
    /// for the tag without its `v` and its suffix.
    pub archive_name: Option<String>,
    /// When present, the package is split into `.001` through this number. Without it a named
    /// package may be whole or in parts.
    pub archive_parts: Option<u16>,
    /// At least one.
    pub systems: Vec<System>,
    /// Only cards of these makers get it; empty means every card.
    pub makers: Vec<CardMaker>,
    /// Cards of these makers do not get it; empty whenever `makers` is not.
    pub not_makers: Vec<CardMaker>,
    /// The rows this build does not take from larp's files and what it gets for a value it
    /// refuses.
    pub rules: Rules,
    /// The version of Microsoft's Direct3D 12 runtime the entry names, when it names one.
    pub direct3d: Option<String>,
    pub engine: Engine,
}

impl Build {
    /// Whether the build is offered on `system` for a card of `maker`, `None` being a maker no
    /// list names.
    pub fn is_for(&self, system: System, maker: Option<CardMaker>) -> bool {
        self.systems.contains(&system) && self.is_for_card(maker)
    }

    /// Whether a card of `maker` gets the build, whatever the system: the card clause of
    /// [`Self::is_for`].
    pub fn is_for_card(&self, maker: Option<CardMaker>) -> bool {
        (self.makers.is_empty() || maker.is_some_and(|maker| self.makers.contains(&maker)))
            && !maker.is_some_and(|maker| self.not_makers.contains(&maker))
    }
}

/// A build the signed list names that this launcher cannot start yet: a card shows it, and
/// nothing can be asked, downloaded, chosen or kept for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Soon {
    pub id: String,
    pub name: String,
    /// The line under the name, when the entry has one.
    pub line: Option<String>,
}

/// A file another mod loads through, downloaded from its maker's releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helper {
    pub id: String,
    pub name: String,
    /// As its maker names it.
    pub licence: String,
    /// One line on who made it.
    pub credits: String,
    /// At least one; no two install the same path.
    pub files: Vec<ModFile>,
}

/// A mod of the curated list, downloaded from its maker's releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mod {
    pub id: String,
    pub name: String,
    /// The line under the name.
    pub line: String,
    /// As its maker names it.
    pub licence: String,
    /// One line on who made it.
    pub credits: String,
    /// The heading it stands under; `None` stands under "Other".
    pub group: Option<String>,
    /// Who made it; `None` shows no maker line.
    pub maker: Option<String>,
    /// It was seen working in the game. Without a word on it nobody has tried it, and its card
    /// says so.
    pub tested: bool,
    /// The ids of the helpers it needs.
    pub needs: Vec<String>,
    /// At least one; no two install the same path.
    pub files: Vec<ModFile>,
}

/// One download of a mod or helper and what of it is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModFile {
    pub file: File,
    /// The paths inside an archive, or the one name a plain file is installed under: at least
    /// one, each relative, without `.` or `..`, and no character Windows refuses in a file name.
    pub installed: Vec<String>,
    /// The folder inside the archive that `installed` counts from, ending in `/`.
    pub within: Option<String>,
}

impl ModFile {
    /// The name the archive holds the installed path `installed` at.
    pub fn source(&self, installed: &str) -> String {
        match &self.within {
            Some(within) => format!("{within}{installed}"),
            None => installed.to_owned(),
        }
    }
}

/// What an entry of `dropped` is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DroppedKind {
    Build,
    Mod,
}

/// Why the list drops a build or a mod, the strictest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// It never starts or loads again.
    Malware,
    /// A build starts after a question; a mod stays as it is.
    Broken,
    /// It goes on as it is and gets no updates.
    Discontinued,
}

/// A build or a mod the list drops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    pub kind: DroppedKind,
    pub id: String,
    /// A build's, as [`repository_link`] writes it.
    pub repository: Option<String>,
    pub reason: Reason,
    /// The sentence the person reads.
    pub text: String,
    /// The tags of the releases of a build that are meant; empty means every one.
    pub versions: Vec<String>,
}

impl Dropped {
    /// What counts for a build that a list named once and neither names nor drops now.
    pub(crate) fn unnamed(build: &Build) -> Self {
        Self {
            kind: DroppedKind::Build,
            id: build.id.clone(),
            repository: None,
            reason: Reason::Discontinued,
            text: default_text(DroppedKind::Build, Reason::Discontinued).to_owned(),
            versions: Vec::new(),
        }
    }
}

/// What the person reads where the list gives no usable text.
fn default_text(kind: DroppedKind, reason: Reason) -> &'static str {
    match (reason, kind) {
        // PLACEHOLDER(copy)
        (Reason::Malware, _) => "SixStar's list calls this harmful.",
        // PLACEHOLDER(copy)
        (Reason::Broken, _) => "SixStar's list calls this broken.",
        // PLACEHOLDER(copy)
        (Reason::Discontinued, DroppedKind::Build) => {
            "SixStar no longer offers this build. It gets no more updates here."
        }
        // PLACEHOLDER(copy)
        (Reason::Discontinued, DroppedKind::Mod) => {
            "SixStar no longer offers this mod. It gets no more updates here."
        }
    }
}

/// An entry of the list, or a part of one, that does not count.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "{part}{}{} is left out: {why}",
    place.map_or_else(String::new, |place| format!(" {place}")),
    id.as_ref().map_or_else(String::new, |id| format!(" ({id})"))
)]
pub struct LeftOut {
    /// The sort of entry.
    pub part: &'static str,
    /// Its place among the entries of its sort, from 1; `None` when there is only one.
    pub place: Option<usize>,
    /// Its id, when it has a usable one.
    pub id: Option<String>,
    pub why: Fault,
}

/// What is wrong with an entry. The text of the list in it is shortened and can be shown.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Fault {
    #[error("it does not have the form this launcher reads: {0}")]
    Shape(String),
    #[error("the {field} is empty")]
    Empty { field: &'static str },
    #[error("the {field} has {length} characters, more than {limit}")]
    TooLong {
        field: &'static str,
        length: usize,
        limit: usize,
    },
    #[error("the {field} has a character that cannot be shown")]
    Hidden { field: &'static str },
    #[error("the {field} \"{text}\" is not a plain word")]
    Word { field: &'static str, text: String },
    #[error("\"{0}\" is not a day like 2026-12-31")]
    Date(String),
    #[error("the address \"{0}\" is not a plain https address")]
    Address(String),
    #[error(
        "the list host \"{0}\" is not a plain https address ending in / or a Tangled or GitFlic list address"
    )]
    Host(String),
    #[error("a file has no address")]
    NoAddress,
    #[error("a file of {0} bytes is not between 1 byte and 10 GB")]
    Size(u64),
    #[error("\"{0}\" is not a SHA-256")]
    Sha256(String),
    #[error("it has no file")]
    NoFile,
    #[error("none of its entries can be used")]
    NoEntry,
    #[error("it has {count} entries, more than {limit}")]
    TooMany { count: usize, limit: usize },
    #[error("\"{0}\" is not a public key")]
    Key(String),
    #[error("this launcher does not know the setting \"{0}\"")]
    UnknownSetting(String),
    #[error("the setting {name} does not take the value \"{value}\"")]
    Value { name: &'static str, value: String },
    #[error("it is for no amount of video memory")]
    Memory,
    #[error("it needs no RAM")]
    Ram,
    #[error("it needs no processor cores")]
    Cores,
    #[error("the measurement on \"{0}\" cannot be true")]
    Measurement(String),
    #[error("it names neither an exit code nor a piece of the log")]
    NoCrash,
    #[error("it names neither a setting nor a step")]
    NoRemedy,
    #[error("it names both a setting and a step")]
    TwoRemedies,
    #[error("an entry before it is for the same")]
    Twice,
    #[error("the repository \"{0}\" is not an https address like https://host/owner/name")]
    Repository(String),
    #[error("the executable \"{0}\" is not a plain path inside the release like bin/start.exe")]
    Executable(String),
    #[error("it is for no system")]
    NoSystem,
    #[error("it names both the card makers it is for and the ones it is not for")]
    Makers,
    #[error("a file has {count} addresses, more than {limit}")]
    Addresses { count: usize, limit: usize },
    #[error("a file installs nothing")]
    NothingInstalled,
    #[error("\"{0}\" is not a plain path inside its file")]
    Installed(String),
    #[error("a plain file is installed under more than one name or in a subfolder")]
    PlainInstalled,
    #[error("\"{0}\" is installed twice")]
    InstalledTwice(String),
    #[error("\"{0}\" is not a plain folder inside its file, ending in /")]
    Within(String),
    #[error("a plain file is installed from the top of its file and has no within")]
    PlainWithin,
    #[error("it needs the helper \"{0}\", which no usable helper of the list has")]
    Needs(String),
    #[error("it needs the helper \"{0}\" twice")]
    NeedsTwice(String),
}

#[derive(Deserialize)]
struct RawFormat {
    format: u64,
}

#[derive(Deserialize)]
struct RawList<'a> {
    serial: u64,
    date: Date,
    stale_after: Date,
    next_key: String,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(borrow)]
    launcher: &'a RawValue,
    #[serde(borrow)]
    larp: Vec<&'a RawValue>,
    #[serde(borrow)]
    proton: &'a RawValue,
    #[serde(borrow)]
    umu: &'a RawValue,
    #[serde(borrow)]
    sdl3: &'a RawValue,
    #[serde(borrow)]
    d3dcompiler: &'a RawValue,
    #[serde(borrow, default, deserialize_with = "present")]
    direct3d: Option<&'a RawValue>,
    #[serde(borrow)]
    presets: Vec<&'a RawValue>,
    #[serde(borrow)]
    fixes: Vec<&'a RawValue>,
    #[serde(borrow, default)]
    builds: Vec<&'a RawValue>,
    #[serde(borrow, default)]
    soon: Vec<&'a RawValue>,
    #[serde(borrow, default)]
    helpers: Vec<&'a RawValue>,
    #[serde(borrow, default)]
    mods: Vec<&'a RawValue>,
    /// Read apart: a list with an unreadable one still counts.
    #[serde(borrow, default, deserialize_with = "present")]
    dropped: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct RawLauncher<'a> {
    version: String,
    news: String,
    #[serde(borrow)]
    files: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
struct RawLauncherFile {
    system: System,
    file: RawFile,
}

#[derive(Deserialize)]
struct RawLarp {
    system: System,
    maker: CardMaker,
    version: String,
    file: RawFile,
    shaders_compile_again: Recompile,
    test_build: bool,
}

#[derive(Deserialize)]
struct RawComponent {
    version: String,
    files: Vec<RawFile>,
}

#[derive(Deserialize)]
struct RawFile {
    addresses: Vec<String>,
    size: u64,
    sha256: String,
    kind: Kind,
}

/// The fields beside the settings are the preset's own limits: one this launcher does not know
/// leaves the preset out, because without it the preset would count on cards it is not for.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPreset {
    id: String,
    name: String,
    line: String,
    memory_from: u32,
    memory_to: Option<u32>,
    ram_from: u32,
    cores_from: u32,
    #[serde(default)]
    needs: Vec<Need>,
    settings: Vec<RawChoice>,
    #[serde(default)]
    measured: Vec<Measurement>,
}

#[derive(Deserialize)]
struct RawChoice {
    name: String,
    value: String,
    source: Source,
    #[serde(default)]
    when: When,
}

#[derive(Deserialize)]
struct RawSetting {
    name: String,
    value: String,
}

/// Like a preset's limits, the fields beside the crash are the fix's own: one this launcher does
/// not know, such as a `when`, leaves the fix out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFix {
    id: String,
    crash: Crash,
    cause: String,
    setting: Option<RawSetting>,
    step: Option<String>,
}

/// A field this launcher does not know leaves the build out: a newer field may narrow where the
/// build is offered, and a size or SHA-256 would claim a check that is never made.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBuild {
    id: String,
    name: String,
    line: String,
    repository: String,
    executable: String,
    systems: Vec<System>,
    #[serde(default)]
    makers: Vec<CardMaker>,
    #[serde(default)]
    not_makers: Vec<CardMaker>,
    #[serde(default, deserialize_with = "present")]
    tag_prefix: Option<String>,
    #[serde(default, deserialize_with = "present")]
    tag_suffix: Option<String>,
    #[serde(default, deserialize_with = "present")]
    archive_name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    archive_parts: Option<u16>,
    #[serde(default)]
    unread: Option<Value>,
    #[serde(default)]
    swaps: Option<Value>,
    #[serde(default)]
    direct3d: Option<String>,
    /// [`offered`] has read it.
    #[serde(default, rename = "engine")]
    _engine: IgnoredAny,
}

/// An entry of the builds: one this launcher can start, or one of an engine only a newer one knows.
enum Offered {
    Build(Box<Build>),
    Soon(Soon),
}

impl Offered {
    fn id(&self) -> &str {
        match self {
            Self::Build(build) => &build.id,
            Self::Soon(soon) => &soon.id,
        }
    }
}

/// A field this launcher does not know is ignored, since a soon entry can start nothing.
#[derive(Deserialize)]
struct RawSoon {
    id: String,
    name: String,
    #[serde(default, deserialize_with = "present")]
    line: Option<String>,
}

// Only omission means no selector. A null must not widen the search.
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

/// Like a build, a mod with a field this launcher does not know is left out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMod {
    id: String,
    name: String,
    line: String,
    licence: String,
    credits: String,
    #[serde(default, deserialize_with = "present")]
    group: Option<String>,
    #[serde(default, deserialize_with = "present")]
    maker: Option<String>,
    #[serde(default)]
    tested: bool,
    #[serde(default, deserialize_with = "present")]
    needs: Option<Vec<String>>,
    files: Vec<RawModFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHelper {
    id: String,
    name: String,
    licence: String,
    credits: String,
    files: Vec<RawModFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawModFile {
    addresses: Vec<String>,
    size: u64,
    sha256: String,
    kind: Kind,
    installed: Vec<String>,
    #[serde(default, deserialize_with = "present")]
    within: Option<String>,
}

/// Reads every entry of one sort and leaves out the ones that break a rule or repeat another.
fn entries<T>(
    part: &'static str,
    raw: &[&RawValue],
    limit: usize,
    left_out: &mut Vec<LeftOut>,
    read: impl Fn(&str) -> Result<T, Fault>,
    same: impl Fn(&T, &T) -> bool,
) -> Result<Vec<T>, Fault> {
    if raw.len() > limit {
        return Err(Fault::TooMany {
            count: raw.len(),
            limit,
        });
    }
    let mut kept: Vec<T> = Vec::new();
    for (index, entry) in raw.iter().enumerate() {
        let why = match read(entry.get()) {
            Ok(new) if kept.iter().any(|old| same(old, &new)) => Fault::Twice,
            Ok(new) => {
                kept.push(new);
                continue;
            }
            Err(why) => why,
        };
        left_out.push(LeftOut {
            part,
            place: Some(index + 1),
            id: id(entry.get()),
            why,
        });
    }
    Ok(kept)
}

/// The id of an entry that may be broken otherwise.
fn id(entry: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Named {
        id: String,
    }
    let named: Named = serde_json::from_str(entry).ok()?;
    word("id", named.id).ok()
}

fn launcher(entry: &str, left_out: &mut Vec<LeftOut>) -> Result<Launcher, Fault> {
    let raw: RawLauncher<'_> = shape(entry)?;
    Ok(Launcher {
        version: word("version", raw.version)?,
        news: text("sentence on what is new", raw.news, MAX_SENTENCE)?,
        files: entries(
            "launcher file",
            &raw.files,
            MAX_ENTRIES,
            left_out,
            launcher_file,
            |old, new| old.system == new.system,
        )?,
    })
}

fn launcher_file(entry: &str) -> Result<LauncherFile, Fault> {
    let raw: RawLauncherFile = shape(entry)?;
    Ok(LauncherFile {
        system: raw.system,
        file: file(raw.file)?,
    })
}

fn larp(entry: &str) -> Result<Larp, Fault> {
    let raw: RawLarp = shape(entry)?;
    Ok(Larp {
        system: raw.system,
        maker: raw.maker,
        version: word("version", raw.version)?,
        file: file(raw.file)?,
        shaders_compile_again: raw.shaders_compile_again,
        test_build: raw.test_build,
    })
}

fn component(part: &'static str, entry: &RawValue) -> Result<Component, Refused> {
    let read = || {
        let raw: RawComponent = shape(entry.get())?;
        if raw.files.is_empty() {
            return Err(Fault::NoFile);
        }
        Ok(Component {
            version: word("version", raw.version)?,
            files: raw.files.into_iter().map(file).collect::<Result<_, _>>()?,
        })
    };
    read().map_err(|why| Refused::Broken { part, why })
}

fn file(raw: RawFile) -> Result<File, Fault> {
    if raw.addresses.is_empty() {
        return Err(Fault::NoAddress);
    }
    if let Some(bad) = raw.addresses.iter().find(|address| !is_address(address)) {
        return Err(Fault::Address(excerpt(bad)));
    }
    if !(1..=MAX_FILE).contains(&raw.size) {
        return Err(Fault::Size(raw.size));
    }
    Ok(File {
        sha256: sha256(&raw.sha256).ok_or_else(|| Fault::Sha256(excerpt(&raw.sha256)))?,
        addresses: raw.addresses,
        size: raw.size,
        kind: raw.kind,
    })
}

/// Takes the plain addresses release pages have: no user, no port, nothing to quote.
pub fn is_address(text: &str) -> bool {
    let Some((host, path)) = text
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    text.len() <= MAX_ADDRESS
        && is_word(host)
        && host.bytes().all(in_host)
        && path.bytes().all(in_path)
}

/// A list host is an `https://` base ending in `/`, its files at that base's root; or one of
/// Tangled's and GitFlic's query shapes, each ending where the file's name follows.
pub fn is_host_base(text: &str) -> bool {
    host_base_allowed(text)
}

fn https_host_base(text: &str) -> bool {
    folder_host_base(text) || tangled_host_base(text) || gitflic_host_base(text)
}

/// An `https://` address ending in `/`, with no query: its files lie at that base's root.
fn folder_host_base(text: &str) -> bool {
    text.ends_with('/') && !text.contains('?') && is_address(text)
}

/// Tangled's list address: `repo`, `ref` and `path` in that order, `path=` last.
fn tangled_host_base(text: &str) -> bool {
    tangled_at(text, "https://api.tangled.org")
}

/// GitFlic's list address: a project's default branch, `file=` last.
fn gitflic_host_base(text: &str) -> bool {
    gitflic_at(text, "https://gitflic.ru")
}

fn tangled_at(text: &str, authority: &str) -> bool {
    const PATH: &str = "/xrpc/org.tangled.temp.git.getBlob?repo=did%3Aplc%3A";
    let Some(rest) = text
        .strip_prefix(authority)
        .and_then(|rest| rest.strip_prefix(PATH))
    else {
        return false;
    };
    let Some((did, tail)) = rest.split_once("&ref=") else {
        return false;
    };
    let Some(branch) = tail.strip_suffix("&path=") else {
        return false;
    };
    text.len() <= MAX_ADDRESS
        && did.len() == 24
        && did.bytes().all(|byte| byte.is_ascii_alphanumeric())
        && branch.split('/').all(is_word)
}

fn gitflic_at(text: &str, authority: &str) -> bool {
    const PATH: &str = "/project/";
    const TAIL: &str = "/blob/raw?file=";
    let Some(rest) = text
        .strip_prefix(authority)
        .and_then(|rest| rest.strip_prefix(PATH))
        .and_then(|rest| rest.strip_suffix(TAIL))
    else {
        return false;
    };
    text.len() <= MAX_ADDRESS
        && rest
            .split_once('/')
            .is_some_and(|(owner, project)| is_word(owner) && is_word(project))
}

#[cfg(test)]
fn host_base_allowed(text: &str) -> bool {
    https_host_base(text) || test_host_base(text)
}

#[cfg(not(test))]
fn host_base_allowed(text: &str) -> bool {
    https_host_base(text)
}

/// The local test server's bases: its root and the two query shapes on it, driven over plain HTTP;
/// no shipped build accepts one.
#[cfg(test)]
fn test_host_base(text: &str) -> bool {
    let Some((port, path)) = text
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    if !(port.bytes().all(|byte| byte.is_ascii_digit())
        && port
            .parse::<u16>()
            .is_ok_and(|number| number != 0 && number.to_string() == port))
    {
        return false;
    }
    if path.is_empty() {
        return text.len() <= MAX_ADDRESS;
    }
    let authority = format!("http://127.0.0.1:{port}");
    tangled_at(text, &authority) || gitflic_at(text, &authority)
}

/// Whether `id` is the shape an own build's id has: `larp-` and 32 lowercase hexadecimal digits,
/// what `larp_build`'s source key gives. No build of a list may have this form.
pub(crate) fn is_own_build_id(id: &str) -> bool {
    id.strip_prefix("larp-").is_some_and(|digits| {
        digits.len() == 32
            && digits
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

/// Whether `host` names this computer or a private network: `localhost` or a name under it, or a
/// loopback, private, shared, link-local or unspecified address, in every spelling IPv4 and IPv6
/// allow. Brackets around an IPv6 address, a zone index after `%` and a trailing dot are read as
/// part of the host.
pub fn is_local_host(host: &str) -> bool {
    const LOCAL_NAMES: [&str; 9] = [
        "localhost",
        "localhost.localdomain",
        "localhost4",
        "localhost4.localdomain4",
        "localhost6",
        "localhost6.localdomain6",
        "ip6-localhost",
        "ip6-loopback",
        "local",
    ];
    let inside = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    let inside = inside.split('%').next().unwrap_or(inside);
    let name = inside.trim_end_matches('.').to_ascii_lowercase();
    if LOCAL_NAMES.contains(&name.as_str())
        || name
            .rsplit_once('.')
            .is_some_and(|(_, last)| last == "localhost" || last == "local")
    {
        return true;
    }
    if let Ok(address) = name.parse::<Ipv6Addr>() {
        return local_v6(address);
    }
    ipv4_any(&name).is_some_and(local_v4)
}

fn local_v4(address: Ipv4Addr) -> bool {
    let octets = address.octets();
    // 198.18.0.0/15 stays allowed: some proxy tools answer every name from it.
    octets[0] == 0
        || octets[0] == 10
        || octets[0] == 127
        || (octets[0] == 100 && octets[1] & 0xc0 == 64)
        || (octets[0] == 169 && octets[1] == 254)
        || (octets[0] == 172 && octets[1] & 0xf0 == 16)
        || (octets[0] == 192 && octets[1] == 168)
        || address.is_broadcast()
}

fn local_v6(address: Ipv6Addr) -> bool {
    if address.is_loopback() || address.is_unspecified() {
        return true;
    }
    let segments = address.segments();
    let first = segments[0];
    // Link-local fe80::/10, unique local fc00::/7 and the deprecated site-local fec0::/10.
    if first & 0xffc0 == 0xfe80 || first & 0xffc0 == 0xfec0 || first & 0xfe00 == 0xfc00 {
        return true;
    }
    let nat64 = segments[..6] == [0x0064, 0xff9b, 0, 0, 0, 0];
    let embedded = segments[..5] == [0, 0, 0, 0, 0] && (segments[5] == 0 || segments[5] == 0xffff);
    if nat64 || embedded {
        return local_v4(Ipv4Addr::new(
            (segments[6] >> 8) as u8,
            segments[6] as u8,
            (segments[7] >> 8) as u8,
            segments[7] as u8,
        ));
    }
    false
}

/// An IPv4 address in any spelling `inet_aton` reads: decimal, octal with a leading zero, hex
/// with `0x`, and the short forms whose last part fills the bytes that are left.
fn ipv4_any(host: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let (last, leading) = parts.split_last()?;
    let mut numbers = Vec::with_capacity(leading.len());
    for part in leading {
        let number = number_part(part)?;
        if number > 0xff {
            return None;
        }
        numbers.push(number);
    }
    let last = number_part(last)?;
    let shift = 8 * (4 - leading.len() as u32);
    if last > (1_u64 << shift) - 1 {
        return None;
    }
    let mut value = 0_u64;
    for number in numbers {
        value = (value << 8) | number;
    }
    let value = (value << shift) | last;
    u32::try_from(value).ok().map(Ipv4Addr::from)
}

fn number_part(part: &str) -> Option<u64> {
    if part.is_empty() {
        return None;
    }
    let (digits, radix) =
        if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            (hex, 16)
        } else if part.len() > 1 && part.starts_with('0') {
            (part, 8)
        } else {
            (part, 10)
        };
    let allowed = |byte: u8| match radix {
        16 => byte.is_ascii_hexdigit(),
        8 => (b'0'..=b'7').contains(&byte),
        _ => byte.is_ascii_digit(),
    };
    if digits.is_empty() || !digits.bytes().all(allowed) {
        return None;
    }
    u64::from_str_radix(digits, radix).ok()
}

/// A repository's own page on a forge, the form a release lookup can name: nothing after its
/// owner and name, with an optional trailing `/` or `.git`, and no local or private host.
pub fn is_repository_link(text: &str) -> bool {
    if !is_address(text) || text.contains('?') {
        return false;
    }
    let Some((host, path)) = text
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    if is_local_host(host) {
        return false;
    }
    let path = path.strip_suffix('/').unwrap_or(path);
    let Some((owner, name)) = path.split_once('/') else {
        return false;
    };
    if name.contains('/') {
        return false;
    }
    let name = name.strip_suffix(".git").unwrap_or(name);
    is_word(owner) && is_word(name)
}

fn in_host(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.')
}

fn in_path(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~%!$&()*+,;=:@/?".contains(&byte)
}

/// A repository's own page on a forge, the form a release lookup can name: nothing after its
/// owner and name, and no local or private host.
fn is_repository(text: &str) -> bool {
    is_address(text)
        && text
            .strip_prefix("https://")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(host, path)| {
                !is_local_host(host)
                    && path
                        .split_once('/')
                        .is_some_and(|(owner, name)| is_word(owner) && is_word(name))
            })
}

/// A path inside a download, as it is installed below a folder of the launcher's own.
pub(crate) fn is_inside(path: &str) -> bool {
    let refused = |character: char| is_hidden(character) || "\\:*?\"<>|".contains(character);
    path.len() <= MAX_PATH
        && path.split('/').all(|name| {
            !matches!(name, "" | "." | "..")
                && !name.ends_with(['.', ' '])
                && !name.chars().any(refused)
        })
}

fn sha256(text: &str) -> Option<[u8; 32]> {
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
        return None;
    };
    let mut sum = [0; 32];
    if pairs.len() != sum.len() {
        return None;
    }
    let half = |digit: u8| char::from(digit).to_digit(16);
    for (byte, &[high, low]) in sum.iter_mut().zip(pairs) {
        *byte = u8::try_from(half(high)? * 16 + half(low)?).ok()?;
    }
    Some(sum)
}

fn preset(entry: &str) -> Result<Preset, Fault> {
    let raw: RawPreset = shape(entry)?;
    if raw.memory_to.is_some_and(|to| to <= raw.memory_from) {
        return Err(Fault::Memory);
    }
    if raw.ram_from == 0 {
        return Err(Fault::Ram);
    }
    if raw.cores_from == 0 {
        return Err(Fault::Cores);
    }
    let needs = raw
        .needs
        .into_iter()
        .map(need)
        .collect::<Result<Vec<_>, _>>()?;
    let twice = needs.iter().enumerate().any(|(at, need)| {
        needs[at + 1..]
            .iter()
            .any(|other| other.output == need.output)
    });
    if twice {
        return Err(Fault::Twice);
    }
    Ok(Preset {
        id: word("id", raw.id)?,
        name: text("name", raw.name, MAX_NAME)?,
        line: text("line under the name", raw.line, MAX_SENTENCE)?,
        memory_from: raw.memory_from,
        memory_to: raw.memory_to,
        ram_from: raw.ram_from,
        cores_from: raw.cores_from,
        needs,
        settings: raw
            .settings
            .into_iter()
            .map(choice)
            .collect::<Result<_, _>>()?,
        measured: raw
            .measured
            .into_iter()
            .map(measurement)
            .collect::<Result<_, _>>()?,
    })
}

fn choice(raw: RawChoice) -> Result<Choice, Fault> {
    let mut when = raw.when;
    when.families = words("card's family", when.families)?;
    Ok(Choice {
        setting: Setting::new(&raw.name, &raw.value)?,
        source: raw.source,
        when,
    })
}

fn measurement(mut reading: Measurement) -> Result<Measurement, Fault> {
    reading.machine = text("machine", reading.machine, MAX_NAME)?;
    reading.card = text("card", reading.card, MAX_NAME)?;
    reading.run = text("run", reading.run, MAX_NAME)?;
    let possible = reading.frames > 0.0
        && (0.0..=reading.frames).contains(&reading.lowest)
        && (0.0..=100.0).contains(&reading.processor_load);
    if !possible {
        return Err(Fault::Measurement(reading.machine));
    }
    Ok(reading)
}

fn need(mut need: Need) -> Result<Need, Fault> {
    if need.video_memory == 0 {
        return Err(Fault::Memory);
    }
    if need.output.width == 0 || need.output.height == 0 {
        return Err(Fault::Shape(format!(
            "its output is {}x{}",
            need.output.width, need.output.height
        )));
    }
    need.source = text("need's source", need.source, MAX_SENTENCE)?;
    Ok(need)
}

fn fix(entry: &str) -> Result<Fix, Fault> {
    let raw: RawFix = shape(entry)?;
    Ok(Fix {
        id: word("id", raw.id)?,
        crash: crash(raw.crash)?,
        cause: text("cause", raw.cause, MAX_SENTENCE)?,
        remedy: match (raw.setting, raw.step) {
            (Some(RawSetting { name, value }), None) => {
                Remedy::Setting(Setting::new(&name, &value)?)
            }
            (None, Some(step)) => Remedy::Step(text("step", step, MAX_SENTENCE)?),
            (None, None) => return Err(Fault::NoRemedy),
            (Some(_), Some(_)) => return Err(Fault::TwoRemedies),
        },
    })
}

fn crash(mut crash: Crash) -> Result<Crash, Fault> {
    if crash.exit_codes.is_empty() && crash.log.is_empty() {
        return Err(Fault::NoCrash);
    }
    if crash.memory_most == Some(0) {
        return Err(Fault::Memory);
    }
    let pieces = |pieces: Vec<String>| {
        pieces
            .into_iter()
            .map(|piece| text("piece of the log", piece, MAX_SENTENCE))
            .collect::<Result<_, _>>()
    };
    crash.log = pieces(crash.log)?;
    crash.log_without = pieces(crash.log_without)?;
    crash.card = crash
        .card
        .map(|card| text("card's name", card, MAX_NAME))
        .transpose()?;
    crash.larp = words("version", crash.larp)?;
    Ok(crash)
}

fn soon(entry: &str) -> Result<Soon, Fault> {
    let raw: RawSoon = shape(entry)?;
    Ok(Soon {
        id: word("id", raw.id)?,
        name: text("name", raw.name, MAX_NAME)?,
        line: raw
            .line
            .map(|line| text("line under the name", line, MAX_SENTENCE))
            .transpose()?,
    })
}

/// An engine this launcher does not know decides what the rest of its entry means, so nothing but
/// the card is read from that.
fn offered(entry: &str) -> Result<Offered, Fault> {
    #[derive(Deserialize)]
    struct Named {
        #[serde(default, deserialize_with = "present")]
        engine: Option<Value>,
    }
    let engine = match shape::<Named>(entry)?.engine {
        None => Some(Engine::Larp),
        Some(engine) => engine.as_str().and_then(Engine::named),
    };
    Ok(match engine {
        Some(engine) => Offered::Build(Box::new(build(entry, engine)?)),
        None => Offered::Soon(soon(entry)?),
    })
}

/// The builds this launcher can start, each with the tag ends that other builds of its repository
/// name as theirs, and the cards of the others.
fn sorted_by_engine(offered: Vec<Offered>) -> (Vec<Build>, Vec<Soon>) {
    let (mut builds, mut unknown) = (Vec::new(), Vec::new());
    for entry in offered {
        match entry {
            Offered::Build(build) => builds.push(*build),
            Offered::Soon(soon) => unknown.push(soon),
        }
    }
    let suffixes: Vec<(String, String)> = builds
        .iter()
        .filter_map(|build| Some((build.repository.clone(), build.tag_suffix.clone()?)))
        .collect();
    for build in &mut builds {
        let own = build.tag_suffix.as_deref().unwrap_or_default();
        build.other_suffixes = suffixes
            .iter()
            .filter(|(repository, suffix)| {
                same_repository(repository, &build.repository) && !own.ends_with(suffix)
            })
            .map(|(_, suffix)| suffix.clone())
            .collect();
    }
    (builds, unknown)
}

fn build(entry: &str, engine: Engine) -> Result<Build, Fault> {
    let raw: RawBuild = shape(entry)?;
    if !is_repository(&raw.repository) {
        return Err(Fault::Repository(excerpt(&raw.repository)));
    }
    if !is_inside(&raw.executable) {
        return Err(Fault::Executable(excerpt(&raw.executable)));
    }
    if let Some(prefix) = &raw.tag_prefix
        && (!is_plain_name(prefix) || prefix.starts_with('-'))
    {
        return Err(Fault::Word {
            field: "tag_prefix",
            text: excerpt(prefix),
        });
    }
    if let Some(suffix) = &raw.tag_suffix
        && !(suffix.len() <= MAX_NAME && is_word(&format!("v{suffix}")))
    {
        return Err(Fault::Word {
            field: "tag_suffix",
            text: excerpt(suffix),
        });
    }
    if let Some(template) = &raw.archive_name {
        let placeholder = if template.contains("{tag}") {
            "{tag}"
        } else {
            "{version}"
        };
        let example = template.replacen(placeholder, "v", 1);
        if template.len() > MAX_PATH
            || !is_word(&example)
            || !crate::engine::builds::is_archive(&example)
        {
            return Err(Fault::Word {
                field: "archive_name",
                text: excerpt(template),
            });
        }
    }
    if let Some(count) = raw.archive_parts
        && (raw.archive_name.is_none() || !(2..=999).contains(&count))
    {
        return Err(Fault::Shape(format!("archive_parts: {count}")));
    }
    if raw.systems.is_empty() {
        return Err(Fault::NoSystem);
    }
    if !raw.makers.is_empty() && !raw.not_makers.is_empty() {
        return Err(Fault::Makers);
    }
    let id = word("id", raw.id)?;
    if is_own_build_id(&id) {
        return Err(Fault::Word {
            field: "id",
            text: excerpt(&id),
        });
    }
    Ok(Build {
        id,
        name: text("name", raw.name, MAX_NAME)?,
        line: text("line under the name", raw.line, MAX_SENTENCE)?,
        repository: raw.repository,
        executable: raw.executable,
        tag_prefix: raw.tag_prefix,
        tag_suffix: raw.tag_suffix,
        other_suffixes: Vec::new(),
        archive_name: raw.archive_name,
        archive_parts: raw.archive_parts,
        systems: raw.systems,
        makers: raw.makers,
        not_makers: raw.not_makers,
        rules: Rules::read(raw.unread.as_ref(), raw.swaps.as_ref()).0,
        direct3d: raw
            .direct3d
            .map(|version| word("direct3d", version))
            .transpose()?,
        engine,
    })
}

fn helper(entry: &str) -> Result<Helper, Fault> {
    let raw: RawHelper = shape(entry)?;
    if raw.files.is_empty() {
        return Err(Fault::NoFile);
    }
    let files = mod_files(raw.files)?;
    Ok(Helper {
        id: word("id", raw.id)?,
        name: text("name", raw.name, MAX_NAME)?,
        licence: text("licence", raw.licence, MAX_NAME)?,
        credits: text("credits line", raw.credits, MAX_SENTENCE)?,
        files,
    })
}

fn curated(entry: &str, helpers: &[Helper]) -> Result<Mod, Fault> {
    let raw: RawMod = shape(entry)?;
    if raw.files.is_empty() {
        return Err(Fault::NoFile);
    }
    let files = mod_files(raw.files)?;
    let id = word("id", raw.id)?;
    let name = text("name", raw.name, MAX_NAME)?;
    let line = text("line under the name", raw.line, MAX_SENTENCE)?;
    let licence = text("licence", raw.licence, MAX_NAME)?;
    let credits = text("credits line", raw.credits, MAX_SENTENCE)?;
    let group = raw
        .group
        .map(|group| text("group", group, MAX_GROUP))
        .transpose()?;
    let maker = raw
        .maker
        .map(|maker| text("maker", maker, MAX_MAKER))
        .transpose()?;
    let needs = raw.needs.unwrap_or_default();
    let mut seen = HashSet::new();
    for needed in &needs {
        if !seen.insert(needed.as_str()) {
            return Err(Fault::NeedsTwice(excerpt(needed)));
        }
        if !helpers.iter().any(|helper| helper.id == *needed) {
            return Err(Fault::Needs(excerpt(needed)));
        }
    }
    Ok(Mod {
        id,
        name,
        line,
        licence,
        credits,
        group,
        maker,
        tested: raw.tested,
        needs,
        files,
    })
}

/// Reads `dropped`. Unlike [`entries`] it keeps what can be read of an entry, because an entry
/// left out would let something harmful start; a fault goes into `left_out` all the same.
fn dropped(raw: Option<&RawValue>, left_out: &mut Vec<LeftOut>) -> Vec<Dropped> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    let whole = |why| LeftOut {
        part: "dropped",
        place: None,
        id: None,
        why,
    };
    let entries: Vec<&RawValue> = match shape(raw.get()) {
        Ok(entries) => entries,
        Err(why) => {
            left_out.push(whole(why));
            return Vec::new();
        }
    };
    if entries.len() > MAX_DROPPED {
        left_out.push(whole(Fault::TooMany {
            count: entries.len(),
            limit: MAX_DROPPED,
        }));
    }
    let mut kept = Vec::new();
    for (index, entry) in entries.iter().take(MAX_DROPPED).enumerate() {
        let mut faults = Vec::new();
        match dropped_entry(entry.get(), &mut faults) {
            Ok(entry) => kept.push(entry),
            Err(why) => faults.push(("dropped", why)),
        }
        left_out.extend(faults.into_iter().map(|(part, why)| LeftOut {
            part,
            place: Some(index + 1),
            id: id(entry.get()),
            why,
        }));
    }
    kept
}

/// One entry of `dropped`: an error only where its kind, id or reason cannot be read. What else
/// cannot be read goes into `faults` with the part of the entry it is.
fn dropped_entry(entry: &str, faults: &mut Vec<(&'static str, Fault)>) -> Result<Dropped, Fault> {
    // Each value alone, so that one nobody can read costs no other.
    let mut fields: BTreeMap<String, &RawValue> = shape(entry)?;
    let mut read = |name: &'static str| -> Result<String, Fault> {
        let value = fields.remove(name).ok_or(Fault::Empty { field: name })?;
        shape(value.get())
    };
    let unknown = |field: &'static str, text: &str| Fault::Word {
        field,
        text: excerpt(text),
    };
    let kind = match read("kind")?.as_str() {
        "build" => DroppedKind::Build,
        "mod" => DroppedKind::Mod,
        other => return Err(unknown("kind", other)),
    };
    let id = word("id", read("id")?)?;
    let reason = match read("reason")?.as_str() {
        "malware" => Reason::Malware,
        "broken" => Reason::Broken,
        "discontinued" => Reason::Discontinued,
        other => {
            faults.push(("dropped reason", unknown("reason", other)));
            Reason::Broken
        }
    };
    let text = read("text")
        .and_then(|sentence| text("text", sentence, MAX_SENTENCE))
        .unwrap_or_else(|why| {
            faults.push(("dropped text", why));
            default_text(kind, reason).to_owned()
        });
    let (mut repository, mut versions) = (None, Vec::new());
    if kind == DroppedKind::Build {
        let link = read("repository").and_then(|link| {
            repository_link(&link).ok_or_else(|| Fault::Repository(excerpt(&link)))
        });
        match link {
            Ok(link) => repository = Some(link),
            Err(why) => faults.push(("dropped repository", why)),
        }
        if let Some(named) = fields.remove("versions") {
            // Tags that cannot be read leave the entry in force for every version.
            match shape::<Vec<String>>(named.get()) {
                Ok(named) if named.is_empty() => faults.push(("dropped versions", Fault::NoEntry)),
                Ok(named) => versions = named,
                Err(why) => faults.push(("dropped versions", why)),
            }
        }
        // No release with such a tag can be installed, so an entry for it alone hits nothing.
        for tag in versions.iter().filter(|tag| !is_plain_name(tag)) {
            faults.push(("dropped versions", unknown("version", tag)));
        }
    }
    for name in fields.keys() {
        let why = Fault::Shape(excerpt(&format!("unknown field `{name}`")));
        faults.push(("dropped field", why));
    }
    Ok(Dropped {
        kind,
        id,
        repository,
        reason,
        text,
        versions,
    })
}

/// Every file of an entry, none installing a path another does.
fn mod_files(raw: Vec<RawModFile>) -> Result<Vec<ModFile>, Fault> {
    let files: Vec<ModFile> = raw.into_iter().map(mod_file).collect::<Result<_, _>>()?;
    // Windows and macOS do not tell names apart by case.
    let mut seen = HashSet::new();
    if let Some(twice) = files
        .iter()
        .flat_map(|file| &file.installed)
        .find(|path| !seen.insert(path.to_ascii_lowercase()))
    {
        return Err(Fault::InstalledTwice(excerpt(twice)));
    }
    Ok(files)
}

fn mod_file(raw: RawModFile) -> Result<ModFile, Fault> {
    if raw.addresses.len() > MAX_ADDRESSES {
        return Err(Fault::Addresses {
            count: raw.addresses.len(),
            limit: MAX_ADDRESSES,
        });
    }
    let file = file(RawFile {
        addresses: raw.addresses,
        size: raw.size,
        sha256: raw.sha256,
        kind: raw.kind,
    })?;
    if raw.installed.is_empty() {
        return Err(Fault::NothingInstalled);
    }
    if let Some(bad) = raw.installed.iter().find(|path| !is_inside(path)) {
        return Err(Fault::Installed(excerpt(bad)));
    }
    if let Some(within) = &raw.within {
        if file.kind == Kind::Plain {
            return Err(Fault::PlainWithin);
        }
        if !is_within(within) {
            return Err(Fault::Within(excerpt(within)));
        }
    }
    let one_name = matches!(raw.installed.as_slice(), [name] if !name.contains('/'));
    if file.kind == Kind::Plain && !one_name {
        return Err(Fault::PlainInstalled);
    }
    Ok(ModFile {
        file,
        installed: raw.installed,
        within: raw.within,
    })
}

/// A folder path inside an archive: relative, ending in `/`, without `.` or `..`.
pub(crate) fn is_within(text: &str) -> bool {
    text.strip_suffix('/')
        .is_some_and(|folder| !folder.is_empty() && is_inside(folder))
}

pub(super) fn public_key(part: &'static str, text: &str) -> Result<Key, Refused> {
    match PublicKey::from_base64(text) {
        Ok(public) => Ok(Key {
            public,
            text: text.to_owned(),
        }),
        Err(_) => Err(Refused::Broken {
            part,
            why: Fault::Key(excerpt(text)),
        }),
    }
}

fn whole<'a, T: Deserialize<'a>>(text: &'a str) -> Result<T, Refused> {
    serde_json::from_str(text).map_err(|error| Refused::Unreadable {
        detail: excerpt(&error.to_string()),
    })
}

fn shape<'a, T: Deserialize<'a>>(entry: &'a str) -> Result<T, Fault> {
    serde_json::from_str(entry).map_err(|error| Fault::Shape(excerpt(&error.to_string())))
}

/// A text that is shown to a person.
fn text(field: &'static str, text: String, limit: usize) -> Result<String, Fault> {
    let length = text.chars().count();
    if length > limit {
        return Err(Fault::TooLong {
            field,
            length,
            limit,
        });
    }
    if text.chars().any(is_hidden) {
        return Err(Fault::Hidden { field });
    }
    if text.trim().is_empty() {
        return Err(Fault::Empty { field });
    }
    Ok(text)
}

/// A text that may become part of a folder name.
fn word(field: &'static str, text: String) -> Result<String, Fault> {
    if text.len() <= MAX_NAME && is_word(&text) {
        Ok(text)
    } else {
        Err(Fault::Word {
            field,
            text: excerpt(&text),
        })
    }
}

fn words(field: &'static str, texts: Vec<String>) -> Result<Vec<String>, Fault> {
    texts.into_iter().map(|text| word(field, text)).collect()
}

/// Letters, digits and `-._+` between a letter or digit at each end: never `..`, a hidden file, a
/// path or an option.
pub(crate) fn is_word(text: &str) -> bool {
    let plain = |byte: &u8| byte.is_ascii_alphanumeric();
    text.as_bytes().first().is_some_and(plain)
        && text.as_bytes().last().is_some_and(plain)
        && text
            .bytes()
            .all(|byte| plain(&byte) || b"-._+".contains(&byte))
}

/// Control characters, and the ones that reorder or hide the text around them.
pub(crate) fn is_hidden(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061c}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
        )
}

/// The start of a foreign text, safe to show.
pub(in crate::engine) fn excerpt(text: &str) -> String {
    let mut characters = text.chars();
    let mut start: String = characters
        .by_ref()
        .take(EXCERPT)
        .map(|character| {
            if is_hidden(character) {
                char::REPLACEMENT_CHARACTER
            } else {
                character
            }
        })
        .collect();
    if characters.next().is_some() {
        start.push_str("...");
    }
    start
}

/// The most members an archive may hold, and the most bytes it may unpack to, as the installer
/// bounds them.
const ARCHIVE_ENTRIES: usize = 4096;
const ARCHIVE_FILE: u64 = 128 << 20;
const ARCHIVE_TOTAL: u64 = 512 << 20;
const ARCHIVE_DEPTH: usize = 16;

/// Why an archive or one of its members cannot be installed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArchiveFault {
    #[error("its archive cannot be read")]
    Unreadable,
    #[error("its archive holds more entries or bytes than the launcher allows")]
    Limit,
    #[error("the member \"{0}\" is too long or too deep")]
    Deep(String),
    #[error("\"{0}\" is not a safe path inside the loading folder")]
    Path(String),
    #[error("\"{0}\" appears twice in the archive")]
    Duplicate(String),
    #[error("\"{0}\" is a link or a special file")]
    Special(String),
    #[error("the folder \"{0}\" holds bytes")]
    FolderSize(String),
    #[error("its archive is damaged or holds a member that cannot be installed")]
    Package,
}

/// The entries and bytes an archive has spent so far.
#[derive(Debug, Default)]
pub struct ArchiveBudget {
    bytes: u64,
    entries: usize,
}

impl ArchiveBudget {
    /// Charges one member to the archive's bounds.
    pub fn entry(&mut self, size: u64) -> Result<(), ArchiveFault> {
        if self.entries == ARCHIVE_ENTRIES
            || size > ARCHIVE_FILE
            || size > ARCHIVE_TOTAL - self.bytes
        {
            return Err(ArchiveFault::Limit);
        }
        self.entries += 1;
        self.bytes += size;
        Ok(())
    }
}

/// Reads every member of a mod's or helper's archive as the installer does, calling `visit` for
/// each file that passes the archive's checks; folders are checked and not visited.
pub fn archive_members<R, E>(
    kind: Kind,
    source: R,
    budget: &mut ArchiveBudget,
    mut visit: impl FnMut(&str, u64, &mut dyn Read) -> Result<(), E>,
) -> Result<(), E>
where
    R: Read + Seek,
    E: From<ArchiveFault>,
{
    let mut seen = HashSet::new();
    match kind {
        Kind::Plain => return Err(ArchiveFault::Package.into()),
        Kind::Zip => {
            let mut zip = zip::ZipArchive::new(source).map_err(|_| ArchiveFault::Unreadable)?;
            if zip.len() > ARCHIVE_ENTRIES || zip.has_duplicate_names() {
                return Err(ArchiveFault::Package.into());
            }
            zip.validate_header_consistency()
                .map_err(|_| ArchiveFault::Package)?;
            for index in 0..zip.len() {
                let mut entry = zip.by_index(index).map_err(|_| ArchiveFault::Package)?;
                let mode = entry.unix_mode().unwrap_or_default() & 0o170_000;
                let folder = entry.is_dir();
                let name = entry
                    .name()
                    .map_err(|_| ArchiveFault::Package)?
                    .replace('\\', "/");
                if entry.is_symlink() || !matches!(mode, 0 | 0o100_000 | 0o040_000) {
                    return Err(ArchiveFault::Special(excerpt(&name)).into());
                }
                budget.entry(entry.size())?;
                member(
                    &name,
                    folder,
                    entry.size(),
                    &mut seen,
                    &mut visit,
                    &mut entry,
                )?;
            }
        }
        _ => {
            let reader = BufReader::new(source);
            let decoded: Box<dyn Read> = match kind {
                Kind::Tar => Box::new(reader),
                Kind::TarGz => Box::new(MultiGzDecoder::new(reader)),
                Kind::TarXz => Box::new(XzReader::new_mem_limit(reader, true, 64 << 10)),
                Kind::TarZst => Box::new(ZstdReader::new(reader)),
                Kind::Plain | Kind::Zip => return Err(ArchiveFault::Package.into()),
            };
            let mut archive = tar::Archive::new(decoded);
            let mut extension = Extension::default();
            for entry in archive
                .entries()
                .map_err(|_| ArchiveFault::Package)?
                .raw(true)
            {
                let mut entry = entry.map_err(|_| ArchiveFault::Package)?;
                let kind = entry.header().entry_type();
                let size = entry.size();
                budget.entry(size)?;
                if kind.is_pax_global_extensions()
                    || kind.is_pax_local_extensions()
                    || kind.is_gnu_longname()
                    || kind.is_gnu_longlink()
                {
                    extension.read(kind, size, &mut entry)?;
                    continue;
                }
                let raw = entry.path_bytes();
                let name = extension.path.as_deref().unwrap_or(&raw);
                let is_folder = kind.is_dir()
                    || kind.is_file()
                        && entry.header().as_ustar().is_none()
                        && name.ends_with(b"/");
                if !is_folder && !kind.is_file()
                    || extension.size.is_some_and(|value| value != size)
                {
                    return Err(ArchiveFault::Package.into());
                }
                let name = str::from_utf8(name)
                    .map_err(|_| ArchiveFault::Path(excerpt(&String::from_utf8_lossy(name))))?
                    .to_owned();
                member(&name, is_folder, size, &mut seen, &mut visit, &mut entry)?;
                extension = Extension::default();
            }
            if extension.local || extension.path.is_some() {
                return Err(ArchiveFault::Package.into());
            }
        }
    }
    Ok(())
}

fn member<E: From<ArchiveFault>>(
    name: &str,
    folder: bool,
    size: u64,
    seen: &mut HashSet<String>,
    visit: &mut impl FnMut(&str, u64, &mut dyn Read) -> Result<(), E>,
    reader: &mut dyn Read,
) -> Result<(), E> {
    let name = if folder {
        name.strip_suffix('/').unwrap_or(name)
    } else {
        name
    };
    archive_path(name)?;
    if !seen.insert(folded(name)) {
        return Err(ArchiveFault::Duplicate(excerpt(name)).into());
    }
    if folder {
        if size != 0 {
            return Err(ArchiveFault::FolderSize(excerpt(name)).into());
        }
        return Ok(());
    }
    visit(name, size, reader)
}

/// The installer's rule for a member's path, without the loading folder's own name.
pub(crate) fn archive_path(name: &str) -> Result<(), ArchiveFault> {
    if name.len() > MAX_PATH || name.split('/').count() > ARCHIVE_DEPTH {
        return Err(ArchiveFault::Deep(excerpt(name)));
    }
    for component in name.split('/') {
        let normalized = folded(component);
        let stem = normalized.split('.').next().unwrap_or_default().trim_end();
        if component.is_empty()
            || component.len() > MAX_PATH
            || normalized.ends_with(['.', ' '])
            || normalized.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            || component.chars().any(component_hidden)
            || device_name(stem)
        {
            return Err(ArchiveFault::Path(excerpt(name)));
        }
    }
    Ok(())
}

/// A character the installer refuses in a member's name.
fn component_hidden(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// The folded name and Windows device names, where the installer does not compile them.
#[cfg(not(any(target_os = "linux", windows)))]
fn folded(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;

    name.nfkc()
        .flat_map(char::to_lowercase)
        .flat_map(char::to_uppercase)
        .nfc()
        .collect()
}

#[cfg(not(any(target_os = "linux", windows)))]
fn device_name(stem: &str) -> bool {
    matches!(
        stem,
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || matches!(
        stem.as_bytes(),
        [b'C', b'O', b'M', b'0'..=b'9'] | [b'L', b'P', b'T', b'0'..=b'9']
    )
}

#[derive(Default)]
struct Extension {
    local: bool,
    path: Option<Vec<u8>>,
    size: Option<u64>,
}

impl Extension {
    fn read(
        &mut self,
        kind: tar::EntryType,
        size: u64,
        reader: &mut dyn Read,
    ) -> Result<(), ArchiveFault> {
        if size > 64 << 10 {
            return Err(ArchiveFault::Limit);
        }
        if kind.is_gnu_longlink() {
            return Err(ArchiveFault::Package);
        }
        let mut bytes = vec![0; usize::try_from(size).map_err(|_| ArchiveFault::Limit)?];
        reader
            .read_exact(&mut bytes)
            .map_err(|_| ArchiveFault::Package)?;
        if kind.is_gnu_longname() {
            if self.path.is_some() {
                return Err(ArchiveFault::Package);
            }
            if bytes.last() == Some(&0) {
                bytes.pop();
            }
            self.path = Some(bytes);
            return Ok(());
        }
        let global = kind.is_pax_global_extensions();
        if self.local
            || !bytes.is_empty()
                && (!bytes.ends_with(b"\n")
                    || bytes.starts_with(b"\n")
                    || bytes.windows(2).any(|pair| pair == b"\n\n"))
        {
            return Err(ArchiveFault::Package);
        }
        self.local = !global;
        for field in tar::PaxExtensions::new(&bytes) {
            let field = field.map_err(|_| ArchiveFault::Package)?;
            match field.key_bytes() {
                b"path" if !global && self.path.is_none() => {
                    self.path = Some(field.value_bytes().to_vec());
                }
                b"size" if !global && self.size.is_none() => {
                    let size = field.value().map_err(|_| ArchiveFault::Package)?;
                    self.size = Some(size.parse().map_err(|_| ArchiveFault::Package)?);
                }
                b"path" | b"size" | b"linkpath" | b"" => return Err(ArchiveFault::Package),
                key if key.starts_with(b"GNU.sparse.") => return Err(ArchiveFault::Package),
                _ => {}
            }
        }
        Ok(())
    }
}

/// Reads all frames of a zstd file, where [`FrameDecoder`] knows one at a time, as the installer
/// does for a tar.zst.
struct ZstdReader<R> {
    source: R,
    frame: FrameDecoder,
}

impl<R: BufRead> ZstdReader<R> {
    fn new(source: R) -> Self {
        Self {
            source,
            frame: FrameDecoder::new(),
        }
    }

    fn skip(&mut self, length: u32) -> io::Result<()> {
        let length = u64::from(length);
        let skipped = io::copy(&mut self.source.by_ref().take(length), &mut io::sink())?;
        if skipped < length {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }
}

impl<R: BufRead> Read for ZstdReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.frame.can_collect() > 0 {
                return self.frame.read(buf);
            }
            if !self.frame.is_finished() {
                self.frame
                    .decode_blocks(&mut self.source, BlockDecodingStrategy::UptoBlocks(1))
                    .map_err(io::Error::other)?;
                continue;
            }
            if self.source.fill_buf()?.is_empty() {
                return Ok(0);
            }
            match self.frame.init(&mut self.source) {
                Ok(()) => {}
                Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                    length,
                    ..
                })) => self.skip(length)?,
                Err(error) => return Err(io::Error::other(error)),
            }
        }
    }
}
