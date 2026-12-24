//! Which preset a computer gets, the frames it shows, and what larp is started with for it.
//!
//! The presets, their limits, their measured runs and the known crashes come with the signed list;
//! this part only reads them. The person's own choice and single changes live in the launcher's
//! settings, apart from the list, so a new list keeps them; they win over the automatic pick.

mod crash;
mod own;
mod rows;

use std::collections::BTreeMap;

#[cfg(any(target_os = "linux", windows))]
use super::hardware::Report;
use super::list::{CardMaker, Fault, List, Overrides, Place, Preset, Setting, Size, Source, When};
use super::state::{OwnPreset, Profile, Settings};

pub use crash::{Run, fix};
pub use own::{PresetChoice, PresetError, choose, delete, rename, save_as, update};
pub use rows::{Graphics, PresetSource, PresetValue, Row, RowValue, graphics};

const MIB: u64 = 1 << 20;
/// larp's recommender gives advice from here down and changes no setting for it.
const LITTLE_RAM: u64 = 16 << 30;
const FEW_THREADS: u32 = 8;

/// What a preset is picked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Computer {
    /// `None` when no card could be asked.
    pub card: Option<Card>,
    /// In bytes.
    pub ram: Option<u64>,
    pub threads: Option<u32>,
    /// The display the game is shown on, in pixels.
    pub display: Option<Size>,
}

#[cfg(any(target_os = "linux", windows))]
impl Computer {
    /// The computer the system check described: its picked card, with no video memory where the
    /// driver said none, its memory, its threads and its display.
    #[must_use]
    pub fn of(report: &Report) -> Self {
        Self {
            card: report.card.as_ref().map(|card| Card {
                name: card.name.clone(),
                maker: CardMaker::of(card),
                video_memory: (card.video_memory > 0).then_some(card.video_memory),
            }),
            ram: report.memory,
            threads: report.threads,
            display: report.display,
        }
    }
}

/// The card the game runs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// As the driver names it.
    pub name: String,
    /// `None` for a maker the list has no name for.
    pub maker: Option<CardMaker>,
    /// In bytes; `None` when the driver did not say.
    pub video_memory: Option<u64>,
}

impl Card {
    /// The family a list's condition names: `rtx20`, `rtx30`, `rtx40` and `rtx50` for NVIDIA's
    /// GeForce RTX cards, `rdna1` to `rdna4` for AMD's Radeon RX cards and for the cards Mesa
    /// names by their `GFX` number; `None` for every other card.
    pub fn family(&self) -> Option<&'static str> {
        match self.maker? {
            CardMaker::Nvidia => models(&self.name, "RTX ").find_map(geforce),
            CardMaker::Amd => models(&self.name, "RX ")
                .find_map(radeon)
                .or_else(|| models(&self.name, "GFX").find_map(graphics_ip)),
            CardMaker::Intel | CardMaker::Apple => None,
        }
    }

    /// In MiB, the unit of a list's limits.
    fn memory(&self) -> Option<u32> {
        self.video_memory
            .map(|bytes| u32::try_from(bytes / MIB).unwrap_or(u32::MAX))
    }

    /// The model a list's measurements name: the driver's name without its parenthesised driver
    /// tag, such as `(RADV NAVI31)` in `AMD Radeon RX 7900 XTX (RADV NAVI31)`.
    fn model(&self) -> &str {
        model_name(&self.name)
    }
}

/// The model a list's measurements name: the driver's name without its parenthesised driver tag,
/// such as `(RADV NAVI31)` in `AMD Radeon RX 7900 XTX (RADV NAVI31)`.
pub(crate) fn model_name(name: &str) -> &str {
    name.strip_suffix(')')
        .and_then(|rest| rest.rsplit_once('('))
        .map_or(name, |(model, _)| model.trim_end())
}

/// The four digits right after each `prefix` in `name`.
fn models<'a>(name: &'a str, prefix: &'a str) -> impl Iterator<Item = [u8; 4]> + 'a {
    name.match_indices(prefix).filter_map(move |(at, _)| {
        let rest = name.get(at + prefix.len()..)?.as_bytes();
        match rest {
            [a, b, c, d, after @ ..]
                if [a, b, c, d].iter().all(|digit| digit.is_ascii_digit())
                    && after.first().is_none_or(|next| !next.is_ascii_digit()) =>
            {
                Some([*a, *b, *c, *d])
            }
            _ => None,
        }
    })
}

/// GeForce numbers end in `50` to `90`; `RTX 4000` and its like are workstation cards of other
/// generations than their first two digits say.
fn geforce(model: [u8; 4]) -> Option<&'static str> {
    let [a, b, c, d] = model;
    if !(b'5'..=b'9').contains(&c) || d != b'0' {
        return None;
    }
    match [a, b] {
        [b'2', b'0'] => Some("rtx20"),
        [b'3', b'0'] => Some("rtx30"),
        [b'4', b'0'] => Some("rtx40"),
        [b'5', b'0'] => Some("rtx50"),
        _ => None,
    }
}

fn radeon(model: [u8; 4]) -> Option<&'static str> {
    match model[0] {
        b'5' => Some("rdna1"),
        b'6' => Some("rdna2"),
        b'7' => Some("rdna3"),
        b'9' => Some("rdna4"),
        _ => None,
    }
}

/// Mesa's RADV names a card it has no marketing name for by its graphics IP, such as `GFX1103`.
fn graphics_ip(model: [u8; 4]) -> Option<&'static str> {
    match &model {
        b"1010" | b"1011" | b"1012" | b"1013" => Some("rdna1"),
        b"1030" | b"1031" | b"1032" | b"1033" | b"1034" | b"1035" | b"1036" => Some("rdna2"),
        b"1100" | b"1101" | b"1102" | b"1103" | b"1150" | b"1151" | b"1152" | b"1153" => {
            Some("rdna3")
        }
        b"1200" | b"1201" => Some("rdna4"),
        _ => None,
    }
}

/// The preset that counts, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Picked<'a> {
    pub preset: &'a Preset,
    pub reason: Reason,
    /// The id the person chose that the list no longer has; the automatic pick counts instead.
    pub gone: Option<String>,
    /// What larp would advise about, without a change to the preset.
    pub advice: Vec<Advice>,
}

/// Why a preset counts, with the facts a sentence names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// The person chose it.
    Chosen,
    /// The list's limits put this card's video memory, in bytes, in it, or nearest below it.
    Card { name: String, video_memory: u64 },
    /// Without a card, or without its video memory, the preset for the least memory counts.
    Unknown { card: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    /// 16 GB or less, in bytes.
    LittleRam(u64),
    /// 8 or fewer.
    FewThreads(u32),
}

/// Picks the preset the person chose, or else one by the card's video memory. `None` only when the
/// list holds no preset.
pub fn pick<'a>(list: &'a List, computer: &Computer, chosen: Option<&str>) -> Option<Picked<'a>> {
    let advice = advice(computer);
    if let Some(preset) = chosen.and_then(|id| list.presets.iter().find(|preset| preset.id == id)) {
        return Some(Picked {
            preset,
            reason: Reason::Chosen,
            gone: None,
            advice,
        });
    }
    let card = computer.card.as_ref();
    let memory = card.and_then(Card::memory);
    let preset = match memory {
        Some(memory) => by_memory(&list.presets, memory),
        None => lightest(&list.presets),
    }?;
    let reason = match (card, card.and_then(|card| card.video_memory)) {
        (Some(card), Some(video_memory)) => Reason::Card {
            name: card.name.clone(),
            video_memory,
        },
        (card, _) => Reason::Unknown {
            card: card.map(|card| card.name.clone()),
        },
    };
    Some(Picked {
        preset,
        reason,
        gone: chosen.map(str::to_owned),
        advice,
    })
}

/// What larp would advise about, without a change to the preset.
fn advice(computer: &Computer) -> Vec<Advice> {
    [
        computer
            .ram
            .filter(|&ram| ram <= LITTLE_RAM)
            .map(Advice::LittleRam),
        computer
            .threads
            .filter(|&threads| threads <= FEW_THREADS)
            .map(Advice::FewThreads),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// A preset a caller shows or starts with: one of the signed list's or one the person saved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PresetRef<'a> {
    /// A preset of the signed list.
    Listed(&'a Preset),
    /// A preset the person saved.
    Own(&'a OwnPreset),
}

impl PresetRef<'_> {
    /// The launch these settings give for `computer`, with the person's changes over them, as the
    /// lists `overrides` hold let it be: with the lists off, a change or an own preset's entry the
    /// table lacks is kept when it names a section of larp's files.
    pub fn launch(
        self,
        overrides: Overrides,
        computer: &Computer,
        changes: &BTreeMap<String, String>,
    ) -> Launch {
        match self {
            Self::Listed(preset) => Launch::new(overrides, Some(preset), computer, changes),
            Self::Own(preset) => Launch::own(overrides, preset, changes),
        }
    }
}

/// What the next start with `settings` gives larp on `computer`: the preset that counts and the
/// launch it makes with the person's changes. The window, `--play`, `print-start` and a bench all
/// ask it, so none can answer the lists' switch by itself. Without a list no preset counts.
pub fn for_start<'a>(
    list: Option<&'a List>,
    computer: &Computer,
    settings: &'a Settings,
) -> (Option<Chosen<'a>>, Launch) {
    let overrides = Overrides::of(settings);
    let changes = &settings.profile_switches;
    let chosen =
        list.and_then(|list| resolve(list, computer, &settings.profile, &settings.own_presets));
    let launch = chosen.as_ref().map_or_else(
        || Launch::new(overrides, None, computer, changes),
        |chosen| chosen.preset().launch(overrides, computer, changes),
    );
    (chosen, launch)
}

/// The person's single changes and the settings of the own preset they chose that the lists leave
/// out of a start with `settings`.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn unusable(settings: &Settings) -> Vec<Unusable> {
    let overrides = Overrides::of(settings);
    let changes = &settings.profile_switches;
    let own = settings.profile.own_name().and_then(|name| {
        let mut presets = settings.own_presets.iter();
        presets.find(|preset| preset.name == name)
    });
    match own {
        Some(preset) => Launch::own(overrides, preset, changes),
        // Neither a preset of the list nor the computer decides whether a change can be used.
        None => Launch::new(overrides, None, &Computer::default(), changes),
    }
    .unusable
}

/// The preset that counts for a computer: one of the list's or one of the person's own.
#[derive(Debug, Clone, PartialEq)]
pub enum Chosen<'a> {
    /// One of the signed list's presets.
    Listed(Picked<'a>),
    /// One of the person's own presets.
    Own(OwnPicked<'a>),
}

/// The person's own preset that counts, and what larp would advise about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnPicked<'a> {
    pub preset: &'a OwnPreset,
    pub advice: Vec<Advice>,
}

impl<'a> Chosen<'a> {
    /// The preset as a [`PresetRef`], for the Graphics page or a launch.
    pub fn preset(&self) -> PresetRef<'a> {
        match self {
            Self::Listed(picked) => PresetRef::Listed(picked.preset),
            Self::Own(picked) => PresetRef::Own(picked.preset),
        }
    }
}

/// The preset that counts for `computer`: the chosen own preset, else the chosen signed-list
/// preset, else one picked by the card's video memory, with what larp would advise. An own preset
/// name that no longer exists falls back to the automatic pick and is named in `gone`.
pub fn resolve<'a>(
    list: &'a List,
    computer: &Computer,
    profile: &Profile,
    own: &'a [OwnPreset],
) -> Option<Chosen<'a>> {
    if let Some(name) = profile.own_name() {
        if let Some(preset) = own.iter().find(|preset| preset.name == name) {
            return Some(Chosen::Own(OwnPicked {
                preset,
                advice: advice(computer),
            }));
        }
        return pick(list, computer, None).map(|picked| {
            Chosen::Listed(Picked {
                gone: Some(name.to_owned()),
                ..picked
            })
        });
    }
    pick(list, computer, profile.listed()).map(Chosen::Listed)
}

/// The first preset whose limits hold `memory`; else, for a card in a gap or above every limit, the
/// one for the most memory below it; else the lightest.
fn by_memory(presets: &[Preset], memory: u32) -> Option<&Preset> {
    presets
        .iter()
        .find(|preset| {
            preset.memory_from <= memory && preset.memory_to.is_none_or(|to| memory < to)
        })
        .or_else(|| {
            presets
                .iter()
                .filter(|preset| preset.memory_from <= memory)
                .reduce(|best, preset| {
                    if preset.memory_from > best.memory_from {
                        preset
                    } else {
                        best
                    }
                })
        })
        .or_else(|| lightest(presets))
}

fn lightest(presets: &[Preset]) -> Option<&Preset> {
    presets.iter().min_by_key(|preset| preset.memory_from)
}

/// A card with less video memory than the preset needs at the size the game is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Short {
    /// The card, as the driver names it.
    pub card: String,
    /// Its video memory, in bytes.
    pub found: u64,
    /// The output size, in pixels.
    pub output: Size,
    /// The video memory the preset needs there, in MiB, as the list says.
    pub needed: u32,
}

/// Whether the card has less video memory than `preset` needs at the output size `launch` gives
/// the game. `None` where the list names no need for that size, where nothing says the size, or
/// where the card's memory is unknown: nobody warns about what nobody knows.
pub fn short(computer: &Computer, preset: &Preset, launch: &Launch) -> Option<Short> {
    let card = computer.card.as_ref()?;
    let found = card.video_memory?;
    let output = launch.value("LARP_RESOLUTION").and_then(size)?;
    let needed = preset
        .needs
        .iter()
        .find(|need| need.output == output)?
        .video_memory;
    (u64::from(needed) > found / MIB).then_some(Short {
        card: card.name.clone(),
        found,
        output,
        needed,
    })
}

/// A size as the settings table writes it, `1920x1080`.
fn size(value: &str) -> Option<Size> {
    let (width, height) = value.split_once('x')?;
    Some(Size {
        width: width.parse().ok()?,
        height: height.parse().ok()?,
    })
}

/// The frames a preset is shown with, and the run they came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Frames {
    /// Average frames a second, without generated ones.
    pub frames: f64,
    /// The card the run was measured on, as the list names it.
    pub card: String,
    /// The machine the run was measured on.
    pub machine: String,
    /// Whether the run's card is this computer's card; `false` makes the frames an estimate.
    pub measured: bool,
}

/// The frames to show for `preset` on the computer's card: the first run measured on the card's
/// model reads as measured; with no such run, the preset's first run is an estimate; a preset with
/// no measured run gives none.
pub fn frames(preset: &Preset, card: Option<&Card>) -> Option<Frames> {
    let on_this_card = card.map(Card::model).and_then(|model| {
        preset
            .measured
            .iter()
            .find(|run| run.card.as_str() == model)
    });
    let (run, measured) = match on_this_card {
        Some(run) => (run, true),
        None => (preset.measured.first()?, false),
    };
    Some(Frames {
        frames: run.frames,
        card: run.card.clone(),
        machine: run.machine.clone(),
        measured,
    })
}

/// What larp is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    /// One for each name, the preset's in its order, then the person's own additions.
    pub settings: Vec<Applied>,
    /// The person's changes this launcher's table does not take, and an own preset's settings
    /// this launcher's table does not take.
    pub unusable: Vec<Unusable>,
    /// Whether the preset's values came from the signed list or from an own preset. For an own
    /// preset, [`By::Preset`] is the preset and [`By::Person`] is the person's single change.
    pub origin: PresetOrigin,
}

/// Where a launch's preset values came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetOrigin {
    /// A preset of the signed list.
    Listed,
    /// A preset the person saved.
    Own,
}

/// One setting, and who wants it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub setting: Setting,
    pub by: By,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Preset(Source),
    Person,
}

/// A change of the person's that is left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unusable {
    pub name: String,
    pub why: Fault,
}

impl Launch {
    /// The settings of a preset for this computer, with the person's changes, by setting name, over
    /// them. Of a preset's choices for one setting, the first whose condition fits counts; when
    /// none fits, larp keeps its own default. The lists `overrides` hold answer for each change: a
    /// key the table lacks is kept when the switch lets it through.
    pub fn new(
        overrides: Overrides,
        preset: Option<&Preset>,
        computer: &Computer,
        changes: &BTreeMap<String, String>,
    ) -> Self {
        let mut launch = Self {
            settings: Vec::new(),
            unusable: Vec::new(),
            origin: PresetOrigin::Listed,
        };
        for choice in preset.iter().flat_map(|preset| &preset.settings) {
            let name = choice.setting.name();
            if fits(&choice.when, computer)
                && !launch.settings.iter().any(|set| set.setting.name() == name)
            {
                launch.settings.push(Applied {
                    setting: choice.setting.clone(),
                    by: By::Preset(choice.source),
                });
            }
        }
        launch.overlay(overrides, changes);
        launch
    }

    /// The settings of an own preset, in setting-name order, with the person's changes over them.
    /// A setting the table does not take is left out with its reason; the rest applies. An own
    /// preset's values carry [`By::Preset`] with [`Source::Larp`] because the list's source does
    /// not know them, and [`Self::origin`] tells them apart from a listed preset's. With the lists
    /// `overrides` hold off, an entry the table lacks is kept when it names a section of larp's
    /// files, and a table row takes any value without a hidden character.
    pub fn own(
        overrides: Overrides,
        preset: &OwnPreset,
        changes: &BTreeMap<String, String>,
    ) -> Self {
        let mut launch = Self {
            settings: Vec::new(),
            unusable: Vec::new(),
            origin: PresetOrigin::Own,
        };
        for (name, value) in &preset.settings {
            match overrides.setting(name, value, None) {
                Ok(setting) => {
                    let applied = Applied {
                        setting,
                        by: By::Preset(Source::Larp),
                    };
                    let applied_name = applied.setting.name().to_owned();
                    launch
                        .unusable
                        .retain(|left_out| left_out.name != applied_name);
                    match launch
                        .settings
                        .iter_mut()
                        .find(|set| set.setting.name() == applied_name)
                    {
                        Some(set) => *set = applied,
                        None => launch.settings.push(applied),
                    }
                }
                Err(why) => launch.unusable.push(Unusable {
                    name: name.clone(),
                    why,
                }),
            }
        }
        launch.overlay(overrides, changes);
        launch
    }

    /// Lays the person's changes over the settings, by name. A change the table does not take is
    /// left out; a name an own preset's setting was left out for is the change's alone now.
    fn overlay(&mut self, overrides: Overrides, changes: &BTreeMap<String, String>) {
        for (name, value) in changes {
            self.unusable.retain(|left_out| left_out.name != *name);
            match overrides.setting(name, value, None) {
                Ok(setting) => {
                    let applied = Applied {
                        setting,
                        by: By::Person,
                    };
                    let applied_name = applied.setting.name().to_owned();
                    self.unusable
                        .retain(|left_out| left_out.name != applied_name);
                    match self
                        .settings
                        .iter_mut()
                        .find(|set| set.setting.name() == applied_name)
                    {
                        Some(set) => *set = applied,
                        None => self.settings.push(applied),
                    }
                }
                Err(why) => self.unusable.push(Unusable {
                    name: name.clone(),
                    why,
                }),
            }
        }
    }

    /// The value larp is started with for `name`, when it is set.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.settings
            .iter()
            .find(|set| set.setting.name() == name)
            .map(|set| set.setting.value())
    }

    /// The environment variables, by name and value.
    pub fn variables(&self) -> impl Iterator<Item = (&str, &str)> {
        self.settings
            .iter()
            .filter(|set| set.setting.place() == Place::Variable && !set.setting.is_default())
            .map(|set| (set.setting.name(), set.setting.value()))
    }

    /// larp's command line options, each followed by its value.
    pub fn arguments(&self) -> impl Iterator<Item = &str> {
        self.settings
            .iter()
            .filter(|set| set.setting.place() == Place::Argument && !set.setting.is_default())
            .flat_map(|set| [set.setting.name(), set.setting.value()])
    }
}

/// Everything a condition gives has to fit; what the computer does not tell fits nothing.
fn fits(when: &When, computer: &Computer) -> bool {
    let card = computer.card.as_ref();
    when.maker
        .is_none_or(|maker| card.is_some_and(|card| card.maker == Some(maker)))
        && (when.families.is_empty()
            || card
                .and_then(Card::family)
                .is_some_and(|family| when.families.iter().any(|named| named == family)))
        && when.memory_from.is_none_or(|least| {
            card.and_then(Card::memory)
                .is_some_and(|memory| memory >= least)
        })
        && when.display_from.is_none_or(|least| {
            computer
                .display
                .is_some_and(|display| covers(display, least))
        })
}

/// At least as wide and as high as `least`, and of the same shape.
fn covers(display: Size, least: Size) -> bool {
    display.width >= least.width
        && display.height >= least.height
        && u64::from(display.width) * u64::from(least.height)
            == u64::from(display.height) * u64::from(least.width)
}
