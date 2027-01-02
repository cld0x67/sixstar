//! The closed table of settings: what a preset, a fix or a person may set, and to which values.
//!
//! A name is on the table only when no value it takes names a path, a library, a program or a
//! file, when the sandbox does not depend on it, and when no value of it is known to take a
//! computer down. `LARP_DLSS_PATH` and `WINEDLLOVERRIDES` load a file, `PROTON_ENABLE_WAYLAND`
//! follows from the sandbox switch, `LARP_WINE_NO_SPARSE` ended a run on an AMD card in a page
//! fault of the card with `1` (measured 2026-12-12) and takes an NVIDIA PC down with `0` (larp's
//! own source), and `LARP_KEEP_GRAPHICS_PIPELINES` is for 64 GB of RAM and more (larp's docs) where
//! the presets are made for 16 GB: none of them is here.
//!
//! The 159 F10 options of the table (larp v1.4.2, with v1.3.1's `first_person` row) are its F10
//! rows. Those with a checked launch name keep it and its route; the others are saved in larp's
//! own files and never become a variable or an argument of the start. An F10 option's `default`
//! leaves larp its own value; a `default` another row takes is an ordinary value of that row.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::content::{Engine, Fault, excerpt};
use crate::engine::host_environment::layout_owned;
use crate::engine::state::Settings;

/// One setting with a value the table allows, or a key the table lacks that the lists switch let
/// through for a section of larp's files. There is no other way to make one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    /// The row of the table, or `None` for a key the table lacks.
    allowed: Option<&'static Allowed>,
    /// For a key the table lacks: the section of larp's files it goes under.
    section: Option<Destination>,
    /// The table's name for a row, and `<section>/<key>` for a key the table lacks.
    name: String,
    value: String,
}

impl Setting {
    pub fn new(name: &str, value: &str) -> Result<Self, Fault> {
        Overrides::strict().setting(name, value, None)
    }

    fn row(allowed: &'static Allowed, value: &str) -> Self {
        Self {
            allowed: Some(allowed),
            section: None,
            name: allowed.name.to_owned(),
            value: value.to_owned(),
        }
    }

    /// The name of a key the table lacks in the flat maps of changes, own presets and imports:
    /// the section of larp's files it goes under ([`Destination::token`]), a slash, then the key.
    pub fn custom_name(section: Destination, key: &str) -> String {
        format!("{}/{}", section.token(), key)
    }

    /// For a key the table lacks: the section of larp's files it goes under and its own key.
    pub fn custom(&self) -> Option<(Destination, &str)> {
        let section = self.section?;
        let (_, key) = self.name.split_once('/')?;
        Some((section, key))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    /// A setting a launch consumer takes: a name with a launch route and a value of that route.
    /// An F10 option kept in larp's files and the F10 `default` sentinel are refused; a literal
    /// `default` another row takes stays a value.
    ///
    /// # Errors
    ///
    /// A [`Fault`] when the table does not know the name or does not take the value.
    pub fn for_launch(name: &str, value: &str) -> Result<Self, Fault> {
        let allowed = ALLOWED
            .iter()
            .find(|allowed| allowed.name == name && allowed.place != Place::File)
            .ok_or_else(|| Fault::UnknownSetting(excerpt(name)))?;
        let setting = Self::new(allowed.name, value)?;
        if setting.is_default() {
            return Err(Fault::Value {
                name: allowed.name,
                value: excerpt(value),
            });
        }
        Ok(setting)
    }

    /// Whether an F10 option holds the editor's `default`: no variable or argument of the
    /// launcher's own, and larp's own default marker or no key in a file. A `default` another row
    /// takes is a value of its own.
    pub fn is_default(&self) -> bool {
        self.allowed.is_some_and(|allowed| allowed.f10.is_some()) && self.value == "default"
    }

    /// The row of the table this setting stands on, or `None` for a key the table lacks.
    pub fn allowed(&self) -> Option<&'static Allowed> {
        self.allowed
    }

    /// Where larp is given the setting.
    pub fn place(&self) -> Place {
        self.allowed.map_or(Place::File, |allowed| allowed.place)
    }

    /// Whether the Proton page's switches decide this setting's name.
    pub(crate) fn switch_decided(&self) -> bool {
        self.allowed.is_some_and(Allowed::switch_decided)
    }
}

/// One row of the table.
#[derive(Debug, PartialEq, Eq)]
pub struct Allowed {
    pub name: &'static str,
    pub place: Place,
    pub values: Values,
    /// Why no value of it can hurt the person's computer or files.
    pub harmless: &'static str,
    /// Present when the row is one of larp's F10 options.
    pub f10: Option<F10>,
}

impl Allowed {
    /// Whether the table takes `value` for this row.
    fn takes(&self, value: &str) -> bool {
        if let Some(f10) = &self.f10
            && (value == "default" || f10.choices.contains(&value))
        {
            return true;
        }
        self.values.take(value)
    }

    /// Whether the Proton page's switches decide this setting's name.
    pub fn switch_decided(&self) -> bool {
        SWITCH_DECIDED.contains(&self.name)
    }
}

/// What a build's entry adds to the table: the rows it does not take from larp's files (`unread`)
/// and what it gets in place of a value it refuses (`swaps`), in the table's spelling.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub swaps: BTreeMap<String, BTreeMap<String, Option<String>>>,
}

/// What a chosen build gets of one row of larp's settings, and by which way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Brought {
    /// The row is not touched: its line, its record mark and an open question stay as they are.
    Untouched,
    /// Nothing is given for the row: the build uses its own default.
    Nothing,
    /// The row takes `default` as larp's files take it today.
    Default,
    /// A line in larp's files holds this value.
    File(String),
    /// A variable carries this value.
    Variable(String),
    /// An argument carries this value.
    Argument(String),
}

/// The table's row `name` names among the Graphics page's rows.
fn rule_row(name: &str) -> Option<&'static Allowed> {
    ALLOWED.iter().find(|allowed| {
        allowed.name == name && allowed.f10.as_ref().is_some_and(|f10| f10.key != "profile")
    })
}

impl Rules {
    /// Reads `unread` and `swaps` as a build's entry writes them: a name or swap the table cannot
    /// take is skipped and named in the returned list, and a name named twice counts once.
    pub fn read(unread: Option<&Value>, swaps: Option<&Value>) -> (Self, Vec<String>) {
        let mut faults = Vec::new();
        let mut rules = Self::default();
        match unread {
            None | Some(Value::Null) => {}
            Some(Value::Array(names)) => {
                for item in names {
                    let Some(name) = item.as_str() else {
                        faults.push("a name in unread is not a word".to_owned());
                        continue;
                    };
                    if rule_row(name).is_none() {
                        faults.push(format!("unread names an unknown setting \"{name}\""));
                    } else if rules.unread.iter().any(|known| known == name) {
                        faults.push(format!("unread names \"{name}\" twice"));
                    } else {
                        rules.unread.push(name.to_owned());
                    }
                }
            }
            Some(_) => faults.push("unread is not a list".to_owned()),
        }
        match swaps {
            None | Some(Value::Null) => {}
            Some(Value::Object(by_row)) => {
                for (name, map) in by_row {
                    let Some(allowed) = rule_row(name) else {
                        faults.push(format!("swaps names an unknown setting \"{name}\""));
                        continue;
                    };
                    let Some(map) = map.as_object() else {
                        faults.push(format!("the swaps of {name} are not an object"));
                        continue;
                    };
                    for (from, to) in map {
                        if !allowed.takes(from) {
                            faults.push(format!("the table does not take {name} = \"{from}\""));
                            continue;
                        }
                        let target = match to {
                            Value::Null => None,
                            Value::String(text) if text == from => {
                                faults.push(format!("{name} swaps \"{from}\" to itself"));
                                continue;
                            }
                            Value::String(text) if allowed.takes(text) => Some(text.clone()),
                            _ => {
                                faults.push(format!("the table does not take {name} = {to}"));
                                continue;
                            }
                        };
                        rules
                            .swaps
                            .entry(name.clone())
                            .or_default()
                            .insert(from.clone(), target);
                    }
                }
            }
            Some(_) => faults.push("swaps is not an object".to_owned()),
        }
        (rules, faults)
    }

    /// Whether `allowed` stands in `unread`: the build does not take the row from larp's files.
    pub fn unread_row(&self, allowed: &Allowed) -> bool {
        self.unread.iter().any(|name| name == allowed.name)
    }

    /// Whether the Graphics page shows `allowed` gray: in `unread` without a variable or argument.
    pub fn unused(&self, allowed: &Allowed) -> bool {
        self.unread_row(allowed) && allowed.place == Place::File
    }

    /// The target of a swap for `value` of the row `name`: `None` without a swap, else the value
    /// given, where `None` is the build's own default.
    pub fn swap(&self, name: &str, value: &str) -> Option<Option<&str>> {
        self.swaps.get(name)?.get(value).map(Option::as_deref)
    }

    /// What a start gives the build for `allowed` when the row's effective value is `wanted`:
    /// nothing, a line in larp's files, a variable or an argument, or that the row is not
    /// touched. `wanted` is `None` where nobody sets the row.
    pub fn brought(&self, allowed: &Allowed, wanted: Option<&str>) -> Brought {
        let unread = self.unread_row(allowed);
        let Some(wanted) = wanted else {
            return if unread {
                Brought::Untouched
            } else {
                Brought::Nothing
            };
        };
        let value = match self.swap(allowed.name, wanted) {
            Some(Some(to)) => to,
            Some(None) => "default",
            None => wanted,
        };
        if unread {
            if allowed.place == Place::File || value == "default" {
                return Brought::Untouched;
            }
            return match allowed.place {
                Place::Variable => Brought::Variable(value.to_owned()),
                Place::Argument => Brought::Argument(value.to_owned()),
                Place::File => Brought::Untouched,
            };
        }
        if value == "default" {
            return Brought::Default;
        }
        if allowed
            .f10
            .as_ref()
            .is_some_and(|f10| f10.write(value).is_some())
        {
            return Brought::File(value.to_owned());
        }
        match allowed.place {
            Place::Variable => Brought::Variable(value.to_owned()),
            Place::Argument => Brought::Argument(value.to_owned()),
            Place::File => Brought::File(value.to_owned()),
        }
    }
}

/// Where a setting goes when larp is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// An environment variable.
    Variable,
    /// A command line option of larp, its value in the argument after it.
    Argument,
    /// Saved in one of larp's own files; never a variable or argument of the start.
    File,
}

/// The values a setting takes, spelled exactly like this. An F10 option also takes its own
/// choices and `default`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Values {
    OneOf(&'static [&'static str]),
    /// A whole number without sign or leading zeros, both ends included.
    Whole {
        least: u32,
        most: u32,
    },
    /// One or more ASCII letters, digits or `._+-=,`, never holding `..` or a path separator, and
    /// never `help`, on which every Wine program prints Wine's usage and ends at once (measured
    /// 2026-12-16).
    Pathless,
}

impl Values {
    fn take(self, value: &str) -> bool {
        match self {
            Self::OneOf(values) => values.contains(&value),
            // The way back refuses `+5` and `05`, which `parse` takes.
            Self::Whole { least, most } => value.parse().is_ok_and(|number: u32| {
                (least..=most).contains(&number) && number.to_string() == value
            }),
            Self::Pathless => {
                !value.is_empty()
                    && value != "help"
                    && !value.contains("..")
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._+-=,".contains(&byte))
            }
        }
    }
}

/// The control larp's F10 option is edited with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Switch,
    Slider,
    Picker,
}

/// larp's own value for an option when neither a preset nor the person sets one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultValue {
    /// One of the option's own choices; `default` is not an extra choice.
    Choice(&'static str),
    /// A fixed value of larp's outside the choices; `default` is a choice too.
    Own(&'static str),
    /// Taken from the title, the display, the layer or what is ready.
    Dynamic,
    /// `keyboard_driving`: larp's default follows the `profile` option, `on` for `classic` and
    /// `off` for a modern or custom profile.
    FollowsProfile,
}

/// The file of larp's an F10 option is saved in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// `settings.ini`, under `[picture]`.
    Picture,
    /// `settings.ini`, under `[untested]`.
    Untested,
    /// `settings.ini`, under `[layer]`: larp's own settings, which are no F10 options.
    Layer,
    /// `menu_style.ini`.
    MenuStyle,
    /// `controls.ini`.
    Controls,
}

impl Destination {
    /// The section's part of a custom setting's name: `picture`, `untested`, `layer`, `menu` or
    /// `controls`.
    pub fn token(self) -> &'static str {
        match self {
            Self::Picture => "picture",
            Self::Untested => "untested",
            Self::Layer => "layer",
            Self::MenuStyle => "menu",
            Self::Controls => "controls",
        }
    }

    /// Whether the section is one of `settings.ini`.
    pub(crate) fn in_settings(self) -> bool {
        match self {
            Self::Picture | Self::Untested | Self::Layer => true,
            Self::MenuStyle | Self::Controls => false,
        }
    }

    /// The section `token` names, if it names one.
    pub fn from_token(token: &str) -> Option<Self> {
        [
            Self::Picture,
            Self::Untested,
            Self::Layer,
            Self::MenuStyle,
            Self::Controls,
        ]
        .into_iter()
        .find(|section| section.token() == token)
    }
}

/// Where an F10 option sits in larp's menu: its group and its section within that group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heading {
    DisplayOutput,
    DisplayPicture,
    DisplayHdr,
    DisplayScreenEffects,
    DisplayFieldOfView,
    DisplayLanguage,
    DisplayWeather,
    DisplayMenu,
    DisplayOther,
    ControlsMouse,
    ControlsCamera,
    ControlsVehicle,
    ControlsController,
    ControlsClassic,
    HudOnScreen,
    HudPanels,
    HudSmallPanel,
    MemoryBudgets,
    UpscalingUpscaler,
    UpscalingDetail,
    FramesFrameGeneration,
    FramesCompatibilityMods,
    FramesLatency,
    FramesMotionBlur,
    Quality,
    Shadows,
    Textures,
    WaterAndVolumetrics,
}

impl Heading {
    /// larp's name of the group the option sits in.
    pub fn group(self) -> &'static str {
        match self {
            Self::DisplayOutput
            | Self::DisplayPicture
            | Self::DisplayHdr
            | Self::DisplayScreenEffects
            | Self::DisplayFieldOfView
            | Self::DisplayLanguage
            | Self::DisplayWeather
            | Self::DisplayMenu
            | Self::DisplayOther => "Display",
            Self::ControlsMouse
            | Self::ControlsCamera
            | Self::ControlsVehicle
            | Self::ControlsController
            | Self::ControlsClassic => "Controls",
            Self::HudOnScreen | Self::HudPanels | Self::HudSmallPanel => "HUD and stats",
            Self::MemoryBudgets => "Memory",
            Self::UpscalingUpscaler | Self::UpscalingDetail => "Upscaling",
            Self::FramesFrameGeneration
            | Self::FramesCompatibilityMods
            | Self::FramesLatency
            | Self::FramesMotionBlur => "Frames",
            Self::Quality => "Quality",
            Self::Shadows => "Shadows",
            Self::Textures => "Textures",
            Self::WaterAndVolumetrics => "Water and volumetrics",
        }
    }

    /// larp's name of the section within the group; `None` where the option has no section.
    pub fn section(self) -> Option<&'static str> {
        match self {
            Self::DisplayOutput => Some("Output"),
            Self::DisplayPicture => Some("Picture"),
            Self::DisplayHdr => Some("HDR"),
            Self::DisplayScreenEffects => Some("Screen effects"),
            Self::DisplayFieldOfView => Some("Field of view"),
            Self::DisplayLanguage => Some("Language"),
            Self::DisplayWeather => Some("Weather"),
            Self::DisplayMenu => Some("Menu"),
            Self::DisplayOther => Some("Other"),
            Self::ControlsMouse => Some("Mouse"),
            Self::ControlsCamera => Some("Camera"),
            Self::ControlsVehicle => Some("Vehicle"),
            Self::ControlsController => Some("Controller"),
            Self::HudOnScreen => Some("On-screen indicators"),
            Self::HudPanels => Some("Performance panels"),
            Self::HudSmallPanel => Some("Small panel"),
            Self::MemoryBudgets => Some("Memory budgets"),
            Self::UpscalingUpscaler => Some("Upscaler"),
            Self::UpscalingDetail => Some("Detail"),
            Self::FramesFrameGeneration => Some("Frame generation"),
            Self::FramesCompatibilityMods => Some("Compatibility mods"),
            Self::FramesLatency => Some("Latency"),
            Self::FramesMotionBlur => Some("Motion blur"),
            Self::ControlsClassic
            | Self::Quality
            | Self::Shadows
            | Self::Textures
            | Self::WaterAndVolumetrics => None,
        }
    }
}

/// How larp's `settings.ini` reader names an F10 option's choices as numbers, from larp's own
/// settings table: a number in the file within `1e-4` of a choice's number is that choice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Numbers {
    /// Every choice's own text as a number (`150%` is `1.5`), with a leading `+` allowed: larp's
    /// number for each choice is that number.
    Text,
    /// Larp counts the choices from `first`, one apart, in the order of `choices`: `0` and `1` for
    /// `off` and `on`, `0` to `3` for the quality levels, `1` to `3` for the frame generators.
    Series { first: f64 },
    /// Larp's own number for each choice, in the order of `choices`.
    Values(&'static [f64]),
}

impl Eq for Numbers {}

/// One of larp's F10 options the launcher can set before the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct F10 {
    /// larp's own key of the option in its menu and files.
    pub key: &'static str,
    /// larp's label of the option in its menu.
    pub label: &'static str,
    pub heading: Heading,
    /// larp's F10 choices, in the order the control shows them: ascending for a slider.
    pub choices: &'static [&'static str],
    pub default: DefaultValue,
    /// Whether larp marks the option as taking effect at the next start.
    pub next_start: bool,
    /// The file of larp's the option is saved in.
    pub saved: Destination,
    /// How larp numbers the option's choices in `settings.ini`; unused in the other two files,
    /// which larp compares as text.
    pub numbers: Numbers,
}

impl F10 {
    /// The control larp's own values make: a switch for an on/off pair, a slider for three or
    /// more numbers, a picker for every other choice.
    pub fn control(&self) -> Control {
        let on_off = self.choices.len() == 2
            && ((self.choices[0] == "off" && self.choices[1] == "on")
                || (self.choices[0] == "on" && self.choices[1] == "off")
                || (self.choices[0] == "0" && self.choices[1] == "1")
                || (self.choices[0] == "1" && self.choices[1] == "0"));
        if on_off {
            return Control::Switch;
        }
        if self.choices.len() >= 3 && self.choices.iter().all(|value| is_number(value)) {
            return Control::Slider;
        }
        Control::Picker
    }

    /// Whether the control offers `default` as a choice, when larp's default is not one of them.
    pub fn default_choice(&self) -> bool {
        matches!(
            self.default,
            DefaultValue::Own(_) | DefaultValue::Dynamic | DefaultValue::FollowsProfile
        )
    }

    /// The value of this option's table that `text`, as found in larp's own file, means, or `None`
    /// when larp's reader for that file would not take it ([`F10::read_export`] reads larp's
    /// settings export, whose reader is another one). The file is the one
    /// [`F10::saved`] names: `settings.ini` matches a choice's text in any case, one of larp's own
    /// numbers for the choices ([`Numbers`]; `0.30` is `0.3`, `1` is `on` for a switch), `default`,
    /// and for `resolution` the words `4k`, `2160p`, `1440p`, `1080p`, `936p` and `720p`;
    /// `menu_style.ini` matches a choice's exact text; `controls.ini` reads each key as larp does
    /// (`enabled` is on unless its text is `0`, `false` or `off`; `keyboard_driving` is on only
    /// for `1`, `true` or `on`; `invert_y` and `wheel_invert` are `1` only for those three words;
    /// `vehicle_auto_center` takes `auto`/`delay`/`pc` and its own `on`/`off` words, else larp's
    /// default; an unreadable `sensitivity` is larp's default `1`, and a number it reads that is
    /// no choice of the table is `None`). In `controls.ini` the older key `mouse_sensitivity`
    /// names `sensitivity` ([`F10::matches_key`]).
    pub fn read(&self, text: &str) -> Option<&'static str> {
        match self.saved {
            Destination::Picture | Destination::Untested | Destination::Layer => {
                self.read_settings(text)
            }
            Destination::MenuStyle => self.choices.iter().copied().find(|choice| *choice == text),
            Destination::Controls => self.read_controls(text),
        }
    }

    /// The value of this option's table that `text` means in larp's settings export, or `None`
    /// where larp's import skips the line. The import reads `[settings]` as `settings.ini`, takes
    /// a choice of `[menu]` in any case, and in `[controls]` takes `1`, `on`, `true` and `yes`, or
    /// `0`, `off`, `false` and `no`, for every switch alike. It skips any other text there, where
    /// larp's reader of `controls.ini` falls back to a value of its own.
    pub fn read_export(&self, text: &str) -> Option<&'static str> {
        match self.saved {
            Destination::Picture | Destination::Untested | Destination::Layer => {
                self.read_settings(text)
            }
            Destination::MenuStyle => self
                .choices
                .iter()
                .copied()
                .find(|choice| choice.eq_ignore_ascii_case(text)),
            Destination::Controls => self.read_exported_controls(text),
        }
    }

    /// The text larp itself writes for `value`, a value of this option's table, into the file
    /// [`F10::saved`] names: the choice's text in `settings.ini` and `menu_style.ini`, and larp's
    /// own spelling in `controls.ini` (`1` for `on`, `0` for `off`, `1.50` for `1.5`). `default`
    /// is `default` in `settings.ini`, and no line in the other two files (`None`); a value
    /// outside larp's choices has no text in its file (`None`).
    pub fn write(&self, value: &str) -> Option<String> {
        if value == "default" {
            return self.saved.in_settings().then(|| "default".to_owned());
        }
        let choice = self
            .choices
            .iter()
            .copied()
            .find(|choice| *choice == value)?;
        match (self.saved, self.key, choice) {
            (
                Destination::Controls,
                "enabled" | "keyboard_driving" | "vehicle_auto_center",
                "on",
            ) => Some("1".to_owned()),
            (
                Destination::Controls,
                "enabled" | "keyboard_driving" | "vehicle_auto_center",
                "off",
            ) => Some("0".to_owned()),
            (Destination::Controls, "sensitivity", choice) => {
                let number = choice.parse::<f32>().ok()?;
                Some(format!("{number:.2}"))
            }
            _ => Some(choice.to_owned()),
        }
    }

    /// Whether `key` names this option in `controls.ini`: its own key in any case and, for
    /// `sensitivity`, the older key `mouse_sensitivity`. larp's other two files match keys
    /// exactly.
    pub fn matches_key(&self, key: &str) -> bool {
        key.eq_ignore_ascii_case(self.key)
            || (self.saved == Destination::Controls
                && self.key == "sensitivity"
                && key.eq_ignore_ascii_case("mouse_sensitivity"))
    }

    fn read_settings(&self, text: &str) -> Option<&'static str> {
        let text = text.trim();
        if text.eq_ignore_ascii_case("default") {
            return Some("default");
        }
        let lookup = if self.key == "resolution" {
            output_size_alias(text)
        } else {
            text
        };
        if let Some(choice) = self
            .choices
            .iter()
            .copied()
            .find(|choice| choice.eq_ignore_ascii_case(lookup))
        {
            return Some(choice);
        }
        let number = text.parse::<f64>().ok()?;
        let index = match self.numbers {
            Numbers::Text => {
                return self.choices.iter().copied().find(|choice| {
                    choice_number(choice).is_some_and(|choice| (choice - number).abs() < 1e-4)
                });
            }
            Numbers::Series { first } => {
                let offset = number - first;
                let step = offset.round();
                if (offset - step).abs() >= 1e-4
                    || !(0.0..self.choices.len() as f64).contains(&step)
                {
                    return None;
                }
                step as usize
            }
            Numbers::Values(values) => values
                .iter()
                .position(|value| (value - number).abs() < 1e-4)?,
        };
        self.choices.get(index).copied()
    }

    fn read_controls(&self, text: &str) -> Option<&'static str> {
        let lowered = text.trim().to_ascii_lowercase();
        let choice = match self.key {
            "profile" => match lowered.as_str() {
                "classic" => "classic",
                "modern" | "default" => "modern",
                "custom" => "custom",
                _ => return None,
            },
            // larp reads `enabled` as on unless its text is one of `0`, `false` or `off`.
            "enabled" => match lowered.as_str() {
                "0" | "false" | "off" => "off",
                _ => "on",
            },
            // larp's `on_off`: on only for `1`, `true` or `on`.
            "keyboard_driving" => match lowered.as_str() {
                "1" | "true" | "on" => "on",
                _ => "off",
            },
            "invert_y" | "wheel_invert" => match lowered.as_str() {
                "1" | "true" | "on" => "1",
                _ => "0",
            },
            "vehicle_auto_center" => match lowered.as_str() {
                "auto" | "delay" | "pc" => "auto",
                "0" | "false" | "no" | "off" => "off",
                // larp's `on` words, and any mode its parser does not know, which leaves it at
                // its default, `on`.
                _ => "on",
            },
            "sensitivity" => {
                let Ok(number) = lowered.parse::<f64>() else {
                    // larp keeps its default when the text is no finite number of at least 0.01.
                    return self.default_value();
                };
                if !number.is_finite() || number < 0.01 {
                    return self.default_value();
                }
                return self.sensitivity_choice(number);
            }
            _ => return None,
        };
        self.choices.contains(&choice).then_some(choice)
    }

    fn read_exported_controls(&self, text: &str) -> Option<&'static str> {
        let lowered = text.trim().to_ascii_lowercase();
        let (on, off) = match self.key {
            "enabled" | "keyboard_driving" | "vehicle_auto_center" => ("on", "off"),
            "invert_y" | "wheel_invert" => ("1", "0"),
            "sensitivity" => return self.sensitivity_choice(lowered.parse().ok()?),
            _ => return self.read_controls(text),
        };
        let choice = match lowered.as_str() {
            "1" | "on" | "true" | "yes" => on,
            "0" | "off" | "false" | "no" => off,
            "auto" | "delay" | "pc" if self.key == "vehicle_auto_center" => "auto",
            _ => return None,
        };
        self.choices.contains(&choice).then_some(choice)
    }

    fn sensitivity_choice(&self, number: f64) -> Option<&'static str> {
        self.choices.iter().copied().find(|choice| {
            choice
                .parse::<f64>()
                .is_ok_and(|choice| (choice - number).abs() < 1e-4)
        })
    }

    /// larp's default choice for the option when it is one of the choices.
    fn default_value(&self) -> Option<&'static str> {
        match self.default {
            DefaultValue::Choice(choice) => self.choices.contains(&choice).then_some(choice),
            DefaultValue::Own(_) | DefaultValue::Dynamic | DefaultValue::FollowsProfile => None,
        }
    }
}

/// larp's keys renamed to their current ones (old key, current key), as larp's settings file
/// renames them when it loads. Only `settings.ini` has them, matched exactly as written.
pub(crate) const RENAMED_KEYS: &[(&str, &str)] = &[
    ("lod_scale", "object_detail_distance"),
    ("tex_lod_scale_global", "texture_distance_all"),
    ("tex_lod_scale_mat_high", "texture_distance_high_mat"),
    ("tex_lod_scale_mat_med", "texture_distance_medium_mat"),
    ("tex_lod_scale_mat_low", "texture_distance_low_mat"),
    ("tex_lod_scale_buildings", "texture_distance_buildings"),
    ("tex_lod_scale_objects", "texture_distance_objects"),
    ("tex_lod_scale_hd", "texture_distance_hd_models"),
    ("tex_lod_scale_orphan_hd", "texture_distance_lone_hd"),
    ("tex_lod_scale_lod", "texture_distance_distant"),
    ("tex_lod_scale_slod1", "texture_distance_far_1"),
    ("tex_lod_scale_slod2", "texture_distance_far_2"),
    ("tex_lod_scale_slod3", "texture_distance_far_3"),
    ("tex_lod_scale_slod4", "texture_distance_far_4"),
    ("max_tex_upgrades_per_frame", "texture_upgrades_a_frame"),
    ("decoration_resolution_shift", "decoration_texture_shift"),
    ("manual_mip_bias", "texture_level_bias"),
    ("ped_max_texture_quality", "people_texture_limit"),
    ("ped_prop_max_texture_quality", "people_props_texture_limit"),
    ("vehicle_max_texture_quality", "vehicle_texture_limit"),
    ("weapon_max_texture_quality", "weapon_texture_limit"),
];

/// The current key of a renamed option's old key; none for any other key.
pub(crate) fn renamed_key(key: &str) -> Option<&'static str> {
    RENAMED_KEYS
        .iter()
        .find(|(old, _)| *old == key)
        .map(|&(_, new)| new)
}

impl F10 {
    /// The current key of an option's renamed old key in `settings.ini`; none for any other key.
    /// larp renames the line when it loads the file, so the old key names the option with larp.
    pub(crate) fn renamed_key(key: &str) -> Option<&'static str> {
        renamed_key(key)
    }
}

/// larp's size words for `resolution`, as `larp` turns them into a size before matching its
/// choices; any other text is trimmed for that match.
fn output_size_alias(text: &str) -> &str {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("4k") || trimmed.eq_ignore_ascii_case("2160p") {
        "3840x2160"
    } else if trimmed.eq_ignore_ascii_case("1440p") {
        "2560x1440"
    } else if trimmed.eq_ignore_ascii_case("1080p") {
        "1920x1080"
    } else if trimmed.eq_ignore_ascii_case("936p") {
        "1664x936"
    } else if trimmed.eq_ignore_ascii_case("720p") {
        "1280x720"
    } else {
        trimmed
    }
}

/// The number larp matches a `settings.ini` value against for this choice: the choice shown as a
/// percentage is its fraction (`150%` is `1.5`), any other numeric choice its own number.
fn choice_number(choice: &str) -> Option<f64> {
    let choice = choice.strip_prefix('+').unwrap_or(choice);
    match choice.strip_suffix('%') {
        Some(percent) => percent.parse::<f64>().ok().map(|number| number / 100.0),
        None => choice.parse::<f64>().ok(),
    }
}

fn is_number(value: &str) -> bool {
    let value = value.trim_end_matches('%');
    let value = value.strip_prefix('+').unwrap_or(value);
    value.parse::<f64>().is_ok()
}

const SWITCH: Values = Values::OneOf(&["0", "1"]);
const VKD3D_LEVELS: Values = Values::OneOf(&["none", "err", "info", "fixme", "warn", "trace"]);
const PICTURE: &str = "changes how the picture is drawn and nothing else";
const FRAMES: &str = "changes how frames are timed or generated and nothing else";
const MEMORY: &str = "a number that caps memory the game uses";
const MEMORY_SETTING: &str = "changes the memory the game may use and nothing else";
const SHADERS: &str = "changes when shaders are compiled or kept in memory, never where";
const DRIVER: &str = "switches one way the graphics driver or larp copies and lays out memory";
const WINDOW: &str = "changes how the game's own window takes the mouse or draws its frame";
const CONTROLS: &str =
    "changes how the game answers the mouse, keyboard or controller and nothing else";
const HUD: &str = "changes what the game's own HUD or performance panel shows and nothing else";

/// The names the Proton page's switches decide: the start takes their values from the switches
/// alone, never from a preset, a fix or a single change.
const SWITCH_DECIDED: [&str; 7] = [
    "PROTON_NO_NTSYNC",
    "PROTON_ENABLE_HDR",
    "DXVK_HDR",
    "LARP_HDR",
    "PROTON_FORCE_HDR",
    "PROTON_NO_WM_DECORATION",
    "WAYLANDDRV_RAWINPUT",
];

/// The name in [`SWITCH_DECIDED`] that `key` names, whatever its case; `None` for any other key.
pub(super) fn switch_owned(key: &str) -> Option<&'static str> {
    SWITCH_DECIDED
        .iter()
        .copied()
        .find(|name| name.eq_ignore_ascii_case(key))
}

const CONSOLE: &[&str] = &["series-x", "series-s"];
const RESOLUTIONS: &[&str] = &[
    "3840x2160",
    "5120x1440",
    "3440x1440",
    "3840x1200",
    "2880x1800",
    "2560x1600",
    "1920x1200",
    "1280x800",
    "2560x1440",
    "1920x1080",
    "1664x936",
    "1280x720",
];
const STREAM_BUDGETS: &[&str] = &[
    "default", "1500", "1750", "2000", "2250", "2500", "2750", "3000", "3250", "3500", "3750",
    "4000", "4250", "4500", "4750", "5000", "5250", "5500", "5750", "6000", "6250", "6500", "6750",
    "7000", "7250", "7500", "7750", "8000",
];
const CARD_BUDGETS: &[&str] = &["default", "4096", "6144", "8192", "10240", "12288"];
const UPSCALERS: &[&str] = &["off", "dlss", "fsr", "xess"];
/// larp's own number for each `upscaler` choice; `dittosr`, which larp numbers 3, is missing.
const UPSCALER_VALUES: &[f64] = &[0.0, 1.0, 2.0, 4.0];
const UPSCALER_MODES: &[&str] = &[
    "native",
    "ultra quality",
    "quality",
    "balanced",
    "performance",
    "ultra performance",
];
const SHARPENING: &[&str] = &[
    "off", "0.05", "0.1", "0.15", "0.2", "0.25", "0.3", "0.35", "0.4", "0.45", "0.5", "0.55",
    "0.6", "0.65", "0.7", "0.75", "0.8", "0.85", "0.9", "0.95", "1",
];
const TEXTURE_DETAILS: &[&str] = &["full", "1 level down", "2 levels down"];
const FRAME_GENERATIONS: &[&str] = &["off", "2x", "3x", "4x", "5x", "6x"];
const FRAME_GENERATORS: &[&str] = &["dlss", "fsr", "mvfg", "xess"];
/// larp's own number for each `frame_generator` choice; `ditto`, which larp numbers 4, is missing.
const FRAME_GENERATOR_VALUES: &[f64] = &[1.0, 2.0, 3.0, 5.0];
const FRAME_RATES: &[&str] = &["15", "20", "25", "30", "35", "40", "45", "50", "55", "60"];
const REFLEXES: &[&str] = &["off", "on", "boost"];
const DISPLAY_MODES: &[&str] = &["windowed", "borderless"];
const HDRS: &[&str] = &["off", "on"];
const HDR_PEAK_NITS: &[&str] = &[
    "400", "500", "600", "700", "800", "900", "1000", "1100", "1200", "1300", "1400", "1500",
    "1600", "1700", "1800", "1900", "2000", "2500", "3000", "4000", "5000", "10000",
];
const HDR_PAPER_WHITES: &[&str] = &[
    "80", "90", "100", "110", "120", "130", "140", "150", "160", "170", "180", "190", "200", "203",
    "210", "220", "230", "240", "250", "260", "270", "280", "290", "300", "310", "320", "330",
    "340", "350", "360", "370", "380", "390", "400", "410", "420", "430", "440", "450", "460",
    "470", "480", "490", "500",
];
const EXPOSURE_CHOICES: &[&str] = &[
    "-2.0", "-1.95", "-1.9", "-1.85", "-1.8", "-1.75", "-1.7", "-1.65", "-1.6", "-1.55", "-1.5",
    "-1.45", "-1.4", "-1.35", "-1.3", "-1.25", "-1.2", "-1.15", "-1.1", "-1.05", "-1.0", "-0.95",
    "-0.9", "-0.85", "-0.8", "-0.75", "-0.7", "-0.65", "-0.6", "-0.55", "-0.5", "-0.45", "-0.4",
    "-0.35", "-0.3", "-0.25", "-0.2", "-0.15", "-0.1", "-0.05", "0.0", "+0.05", "+0.1", "+0.15",
    "+0.2", "+0.25", "+0.3", "+0.35", "+0.4", "+0.45", "+0.5", "+0.55", "+0.6", "+0.65", "+0.7",
    "+0.75", "+0.8", "+0.85", "+0.9", "+0.95", "+1.0", "+1.05", "+1.1", "+1.15", "+1.2", "+1.25",
    "+1.3", "+1.35", "+1.4", "+1.45", "+1.5", "+1.55", "+1.6", "+1.65", "+1.7", "+1.75", "+1.8",
    "+1.85", "+1.9", "+1.95", "+2.0",
];
const FOV_DEGREES: &[&str] = &[
    "80", "81", "82", "83", "84", "85", "86", "87", "88", "89", "90", "91", "92", "93", "94", "95",
    "96", "97", "98", "99", "100", "101", "102", "103", "104", "105", "106", "107", "108", "109",
    "110", "111", "112", "113", "114", "115", "116", "117", "118", "119", "120",
];
const DISTANCE_SCALES: &[&str] = &[
    "0.25", "0.3", "0.35", "0.4", "0.45", "0.5", "0.55", "0.6", "0.65", "0.7", "0.75", "0.8",
    "0.85", "0.9", "0.95", "1", "1.05", "1.1", "1.15", "1.2", "1.25", "1.3", "1.35", "1.4", "1.45",
    "1.5", "1.55", "1.6", "1.65", "1.7", "1.75", "1.8", "1.85", "1.9", "1.95", "2", "2.25", "2.5",
    "2.75", "3", "3.25", "3.5", "3.75", "4",
];
/// larp's own number for each `resolution` choice: width times 65536 plus height.
const RESOLUTION_VALUES: &[f64] = &[
    251_660_400.0,
    335_545_760.0,
    225_445_280.0,
    251_659_440.0,
    188_745_480.0,
    167_773_760.0,
    125_830_320.0,
    83_886_880.0,
    167_773_600.0,
    125_830_200.0,
    109_052_840.0,
    83_886_800.0,
];
/// larp's own number for each `upscaler_mode` choice: the render size's share of the output.
const UPSCALER_MODE_VALUES: &[f64] = &[1.0, 0.77, 2.0 / 3.0, 0.58, 0.5, 1.0 / 3.0];
/// larp's own number for each `upscaler_sharpening` choice: `off` is 0.
const SHARPENING_VALUES: &[f64] = &[
    0.0, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.35, 0.4, 0.45, 0.5, 0.55, 0.6, 0.65, 0.7, 0.75, 0.8,
    0.85, 0.9, 0.95, 1.0,
];
/// larp's own number for each `shadow_sharpness` choice: the percent as it stands, `off` is 0.
const SHADOW_SHARPNESS_VALUES: &[f64] = &[
    0.0, 5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 75.0,
    80.0, 85.0, 90.0, 95.0, 100.0,
];
/// larp's own number for each `background_fps` choice: `off` is 0.
const BACKGROUND_FPS_VALUES: &[f64] = &[0.0, 5.0, 10.0, 15.0, 20.0, 30.0, 60.0];
/// larp's own number for each `color_filter` choice: `off` is 0, the percent as it stands.
const COLOR_FILTER_VALUES: &[f64] = &[
    0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0,
];

pub static ALLOWED: &[Allowed] = &[
    Allowed {
        name: "--console",
        place: Place::Argument,
        values: Values::OneOf(CONSOLE),
        harmless: PICTURE,
        f10: Some(F10 {
            key: "console",
            label: "Console",
            heading: Heading::DisplayOutput,
            choices: CONSOLE,
            default: DefaultValue::Choice("series-x"),
            next_start: true,
            saved: Destination::MenuStyle,
            numbers: Numbers::Text,
        }),
    },
    Allowed {
        name: "LARP_DISPLAY_MODE",
        place: Place::Variable,
        values: Values::OneOf(DISPLAY_MODES),
        harmless: PICTURE,
        f10: Some(F10 {
            key: "display_mode",
            label: "Window mode",
            heading: Heading::DisplayOutput,
            choices: DISPLAY_MODES,
            default: DefaultValue::Choice("windowed"),
            next_start: false,
            saved: Destination::MenuStyle,
            numbers: Numbers::Text,
        }),
    },
    option(
        "tearing",
        "Allow tearing",
        Heading::DisplayOutput,
        &["1", "0"],
        DefaultValue::Choice("1"),
        false,
        Destination::MenuStyle,
    ),
    Allowed {
        name: "LARP_RESOLUTION",
        place: Place::Variable,
        values: Values::OneOf(RESOLUTIONS),
        harmless: PICTURE,
        f10: Some(F10 {
            key: "resolution",
            label: "Resolution",
            heading: Heading::DisplayOutput,
            choices: RESOLUTIONS,
            default: DefaultValue::Dynamic,
            next_start: true,
            saved: Destination::Picture,
            numbers: Numbers::Values(RESOLUTION_VALUES),
        }),
    },
    Allowed {
        name: "LARP_FRAME_RATE",
        place: Place::Variable,
        values: Values::Whole {
            least: 1,
            most: 1000,
        },
        harmless: FRAMES,
        f10: Some(F10 {
            key: "frame_rate",
            label: "Frame-rate cap",
            heading: Heading::DisplayOutput,
            choices: FRAME_RATES,
            default: DefaultValue::Dynamic,
            next_start: false,
            saved: Destination::Picture,
            numbers: Numbers::Text,
        }),
    },
    option_with_numbers(
        "background_fps",
        "Background FPS",
        Heading::DisplayOutput,
        &["off", "5", "10", "15", "20", "30", "60"],
        DefaultValue::Choice("off"),
        false,
        Destination::Picture,
        Numbers::Values(BACKGROUND_FPS_VALUES),
    ),
    option(
        "sync_interval",
        "Sync interval",
        Heading::DisplayOutput,
        &["1", "2", "3", "4"],
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    option(
        "stretch",
        "Stretch to the window",
        Heading::DisplayOutput,
        &["0", "1"],
        DefaultValue::Choice("0"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "gamma",
        "Gamma",
        Heading::DisplayPicture,
        &[
            "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
            "16", "17", "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29",
            "30",
        ],
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    option(
        "exposure",
        "Exposure (EV)",
        Heading::DisplayPicture,
        EXPOSURE_CHOICES,
        DefaultValue::Choice("0.0"),
        false,
        Destination::Picture,
    ),
    Allowed {
        name: "LARP_HDR",
        place: Place::Variable,
        values: SWITCH,
        harmless: PICTURE,
        f10: Some(F10 {
            key: "hdr",
            label: "HDR10 output",
            heading: Heading::DisplayHdr,
            choices: HDRS,
            default: DefaultValue::Choice("off"),
            next_start: true,
            saved: Destination::Picture,
            numbers: Numbers::Series { first: 0.0 },
        }),
    },
    Allowed {
        name: "LARP_HDR_PAPER_WHITE",
        place: Place::Variable,
        values: Values::Whole {
            least: 80,
            most: 500,
        },
        harmless: PICTURE,
        f10: Some(F10 {
            key: "hdr_paper_white",
            label: "HDR paper white (nits)",
            heading: Heading::DisplayHdr,
            choices: HDR_PAPER_WHITES,
            default: DefaultValue::Choice("150"),
            next_start: false,
            saved: Destination::Picture,
            numbers: Numbers::Text,
        }),
    },
    Allowed {
        name: "LARP_HDR_MAX_NITS",
        place: Place::Variable,
        values: Values::Whole {
            least: 200,
            most: 10_000,
        },
        harmless: PICTURE,
        f10: Some(F10 {
            key: "hdr_peak_nits",
            label: "HDR peak brightness (nits)",
            heading: Heading::DisplayHdr,
            choices: HDR_PEAK_NITS,
            default: DefaultValue::Dynamic,
            next_start: true,
            saved: Destination::Picture,
            numbers: Numbers::Text,
        }),
    },
    option(
        "vignette",
        "Vignette",
        Heading::DisplayScreenEffects,
        &["off", "on"],
        DefaultValue::Choice("on"),
        false,
        Destination::Picture,
    ),
    option(
        "screen_gradient",
        "Screen gradient",
        Heading::DisplayScreenEffects,
        &["off", "on"],
        DefaultValue::Choice("on"),
        false,
        Destination::Picture,
    ),
    option(
        "film_grain",
        "Film grain",
        Heading::DisplayScreenEffects,
        &["off", "on"],
        DefaultValue::Choice("on"),
        false,
        Destination::Picture,
    ),
    option(
        "lens_flares",
        "Lens flares",
        Heading::DisplayScreenEffects,
        &["off", "on"],
        DefaultValue::Choice("on"),
        false,
        Destination::Picture,
    ),
    option_with_numbers(
        "color_filter",
        "Color tint",
        Heading::DisplayScreenEffects,
        &[
            "off", "10%", "20%", "30%", "40%", "50%", "60%", "70%", "80%", "90%", "100%",
        ],
        DefaultValue::Choice("100%"),
        false,
        Destination::Picture,
        Numbers::Values(COLOR_FILTER_VALUES),
    ),
    option(
        "heat_haze",
        "Heat haze",
        Heading::DisplayScreenEffects,
        &["1", "0"],
        DefaultValue::Choice("1"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "depth_of_field",
        "Depth of field",
        Heading::DisplayScreenEffects,
        &["1", "0"],
        DefaultValue::Choice("1"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "fov_third_on_foot",
        "FOV: third person, on foot",
        Heading::DisplayFieldOfView,
        FOV_DEGREES,
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    option(
        "fov_third_vehicle",
        "FOV: third person, vehicle",
        Heading::DisplayFieldOfView,
        FOV_DEGREES,
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    option(
        "fov_first_on_foot",
        "FOV: first person, on foot",
        Heading::DisplayFieldOfView,
        FOV_DEGREES,
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    option(
        "fov_first_vehicle",
        "FOV: first person, vehicle",
        Heading::DisplayFieldOfView,
        FOV_DEGREES,
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    series_option(
        "language",
        "Language",
        Heading::DisplayLanguage,
        &[
            "en", "de", "fr", "pl", "tr", "zh-CN", "zh-TW", "es", "pt-BR", "ru", "it",
        ],
        DefaultValue::Own("auto"),
        false,
        Destination::Picture,
        0.0,
    ),
    option(
        "game_language",
        "Game language",
        Heading::DisplayLanguage,
        &[
            "auto", "en-US", "de-DE", "fr-FR", "it-IT", "es-ES", "es-MX", "pt-BR", "pl-PL",
            "ru-RU", "ko-KR", "zh-CN", "zh-TW",
        ],
        DefaultValue::Choice("auto"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "weather_fix",
        "Weather fix",
        Heading::DisplayWeather,
        &["off", "on"],
        DefaultValue::Choice("off"),
        true,
        Destination::Picture,
    ),
    option(
        "weather_rain_sky",
        "Rain clouds",
        Heading::DisplayWeather,
        &["off", "on"],
        DefaultValue::Choice("off"),
        true,
        Destination::Picture,
    ),
    option(
        "style",
        "Menu style",
        Heading::DisplayMenu,
        &["classic", "new"],
        DefaultValue::Choice("classic"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "see",
        "Menu background transparency",
        Heading::DisplayMenu,
        &["0", "10", "20", "30", "40", "50", "60", "70", "80"],
        DefaultValue::Choice("20"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "text",
        "Interface text size",
        Heading::DisplayMenu,
        &["small", "medium", "large", "xlarge"],
        DefaultValue::Choice("small"),
        false,
        Destination::MenuStyle,
    ),
    series_option(
        "hud_placement",
        "HUD placement",
        Heading::DisplayOther,
        &["centered", "screen edges"],
        DefaultValue::Choice("centered"),
        false,
        Destination::Picture,
        0.0,
    ),
    option(
        "hud_scale",
        "HUD scale",
        Heading::DisplayOther,
        &[
            "50%", "55%", "60%", "65%", "70%", "75%", "80%", "85%", "90%", "95%", "100%", "105%",
            "110%", "115%", "120%", "125%", "130%", "135%", "140%", "145%", "150%",
        ],
        DefaultValue::Choice("100%"),
        false,
        Destination::Picture,
    ),
    option(
        "sensitivity",
        "Mouse sensitivity",
        Heading::ControlsMouse,
        &["0.25", "0.5", "0.75", "1", "1.25", "1.5", "2", "3"],
        DefaultValue::Choice("1"),
        false,
        Destination::Controls,
    ),
    option(
        "invert_y",
        "Invert mouse Y",
        Heading::ControlsMouse,
        &["0", "1"],
        DefaultValue::Choice("0"),
        false,
        Destination::Controls,
    ),
    option(
        "wheel_invert",
        "Invert mouse wheel",
        Heading::ControlsMouse,
        &["0", "1"],
        DefaultValue::Choice("0"),
        false,
        Destination::Controls,
    ),
    option(
        "native_kbm",
        "Native keyboard and mouse",
        Heading::ControlsMouse,
        &["0", "1"],
        DefaultValue::Choice("0"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "first_person",
        "First-person view",
        Heading::ControlsCamera,
        &["off", "on"],
        DefaultValue::Choice("off"),
        false,
        Destination::Picture,
    ),
    option(
        "first_person_on_foot",
        "First person on foot",
        Heading::ControlsCamera,
        &["off", "on"],
        DefaultValue::Choice("on"),
        false,
        Destination::Picture,
    ),
    option(
        "first_person_vehicle",
        "First person in vehicles",
        Heading::ControlsCamera,
        &["off", "on"],
        DefaultValue::Choice("on"),
        false,
        Destination::Picture,
    ),
    option(
        "vehicle_auto_center",
        "Auto-center the camera when driving",
        Heading::ControlsCamera,
        &["on", "auto", "off"],
        DefaultValue::Choice("on"),
        false,
        Destination::Controls,
    ),
    option(
        "keyboard_driving",
        "Keyboard driving",
        Heading::ControlsVehicle,
        &["on", "off"],
        DefaultValue::FollowsProfile,
        false,
        Destination::Controls,
    ),
    option(
        "controls",
        "Input mode",
        Heading::ControlsController,
        &["auto", "direct", "mnk", "pad"],
        DefaultValue::Choice("auto"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "prompts",
        "Button icons",
        Heading::ControlsController,
        &["auto", "xbox", "playstation", "nintendo", "keys"],
        DefaultValue::Choice("auto"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "ds_triggers",
        "DualSense adaptive triggers",
        Heading::ControlsController,
        &["auto", "1", "0"],
        DefaultValue::Choice("auto"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "ds_trigger_strength",
        "DualSense trigger intensity",
        Heading::ControlsController,
        &["strong", "medium", "weak", "off"],
        DefaultValue::Choice("strong"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "ds_lightbar",
        "DualSense light bar",
        Heading::ControlsController,
        &["dynamic", "off", "blue", "red", "amber", "magenta", "white"],
        DefaultValue::Choice("dynamic"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "ds_haptics",
        "DualSense USB haptics",
        Heading::ControlsController,
        &["auto", "1", "0"],
        DefaultValue::Choice("auto"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "haptics_gain",
        "DualSense haptics gain",
        Heading::ControlsController,
        &[
            "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14",
        ],
        DefaultValue::Choice("8"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "profile",
        "Controls profile",
        Heading::ControlsClassic,
        &["classic", "modern", "custom"],
        DefaultValue::Choice("classic"),
        false,
        Destination::Controls,
    ),
    option(
        "enabled",
        "Mouse & keyboard",
        Heading::ControlsClassic,
        &["on", "off"],
        DefaultValue::Choice("on"),
        false,
        Destination::Controls,
    ),
    option(
        "advisor",
        "Start-up advice",
        Heading::HudOnScreen,
        &["1", "0"],
        DefaultValue::Choice("1"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "perf_overlay",
        "Performance panel at start (F9)",
        Heading::HudPanels,
        &["0", "mini", "1", "full"],
        DefaultValue::Choice("0"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "panel_corner",
        "Panel corner",
        Heading::HudPanels,
        // `below-status-bars` is missing: its name widens the column of every row.
        &["top-left", "top-right", "bottom-left", "bottom-right"],
        DefaultValue::Choice("top-left"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "panel_scale",
        "Panels size",
        Heading::HudPanels,
        &[
            "50", "55", "60", "65", "70", "75", "80", "85", "90", "95", "100", "105", "110", "115",
            "120", "125", "130", "135", "140", "145", "150",
        ],
        DefaultValue::Choice("100"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "panel_opacity",
        "Panel background",
        Heading::HudPanels,
        &[
            "0", "5", "10", "15", "20", "25", "30", "35", "40", "45", "50", "55", "60", "65", "70",
            "75", "80", "85", "90", "95", "100",
        ],
        DefaultValue::Choice("50"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "panel_color",
        "Panel colour",
        Heading::HudPanels,
        &[
            "black", "plum", "graphite", "navy", "petrol", "forest", "wine", "violet", "brown",
            "midnight",
        ],
        DefaultValue::Choice("black"),
        false,
        Destination::MenuStyle,
    ),
    option(
        "panel_small_detail",
        "Frame time and 1% low",
        Heading::HudSmallPanel,
        &["1", "0"],
        DefaultValue::Choice("1"),
        false,
        Destination::MenuStyle,
    ),
    Allowed {
        name: "--stream-budget",
        place: Place::Argument,
        values: BUDGET,
        harmless: MEMORY,
        f10: Some(F10 {
            key: "stream_budget",
            label: "Streaming budget",
            heading: Heading::MemoryBudgets,
            choices: STREAM_BUDGETS,
            default: DefaultValue::Choice("default"),
            next_start: true,
            saved: Destination::MenuStyle,
            numbers: Numbers::Text,
        }),
    },
    Allowed {
        name: "--card-budget",
        place: Place::Argument,
        values: BUDGET,
        harmless: MEMORY,
        f10: Some(F10 {
            key: "card_budget",
            label: "VRAM limit",
            heading: Heading::MemoryBudgets,
            choices: CARD_BUDGETS,
            default: DefaultValue::Choice("default"),
            next_start: true,
            saved: Destination::MenuStyle,
            numbers: Numbers::Text,
        }),
    },
    option(
        "nvapi_cvv",
        "NVAPI CPU-Visible VRAM (CVV)",
        Heading::MemoryBudgets,
        &["off", "on"],
        DefaultValue::Choice("off"),
        true,
        Destination::Picture,
    ),
    Allowed {
        name: "LARP_UPSCALER",
        place: Place::Variable,
        // `dittosr` is missing: it loads a library the launcher does not download.
        values: Values::OneOf(UPSCALERS),
        harmless: "picks between the upscalers larp ships, and names none of their files",
        f10: Some(F10 {
            key: "upscaler",
            label: "Upscaler",
            heading: Heading::UpscalingUpscaler,
            choices: UPSCALERS,
            default: DefaultValue::Dynamic,
            next_start: false,
            saved: Destination::Picture,
            numbers: Numbers::Values(UPSCALER_VALUES),
        }),
    },
    Allowed {
        name: "LARP_UPSCALER_SCALE",
        place: Place::Variable,
        values: Values::OneOf(UPSCALER_MODES),
        harmless: PICTURE,
        f10: Some(F10 {
            key: "upscaler_mode",
            label: "Upscaler mode",
            heading: Heading::UpscalingUpscaler,
            choices: UPSCALER_MODES,
            default: DefaultValue::Choice("performance"),
            next_start: false,
            saved: Destination::Picture,
            numbers: Numbers::Values(UPSCALER_MODE_VALUES),
        }),
    },
    series_option(
        "scaling_mode",
        "Render scale (title's)",
        Heading::UpscalingUpscaler,
        &[
            "1/1", "1/2", "2/3", "3/4", "4/5", "5/6", "7/8", "9/10", "11/12", "14/15", "29/30",
        ],
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
        0.0,
    ),
    series_option(
        "upscaler_stabilise",
        "DLSS stabilizer",
        Heading::UpscalingUpscaler,
        &["off", "notch", "temporal", "on", "strong"],
        DefaultValue::Choice("on"),
        false,
        Destination::Picture,
        0.0,
    ),
    option(
        "dlss_preset",
        "DLSS preset",
        Heading::UpscalingUpscaler,
        &["auto", "J", "K", "L", "M"],
        DefaultValue::Choice("auto"),
        true,
        Destination::MenuStyle,
    ),
    Allowed {
        name: "LARP_SHARPENING",
        place: Place::Variable,
        values: Values::OneOf(SHARPENING),
        harmless: PICTURE,
        f10: Some(F10 {
            key: "upscaler_sharpening",
            label: "Upscaler sharpening",
            heading: Heading::UpscalingUpscaler,
            choices: SHARPENING,
            default: DefaultValue::Choice("0.2"),
            next_start: false,
            saved: Destination::Picture,
            numbers: Numbers::Values(SHARPENING_VALUES),
        }),
    },
    option(
        "ray_reconstruction",
        "Ray Reconstruction",
        Heading::UpscalingUpscaler,
        &["off", "on"],
        DefaultValue::Choice("off"),
        false,
        Destination::Picture,
    ),
    option(
        "taa",
        "Temporal anti-aliasing",
        Heading::UpscalingDetail,
        &["0", "1", "2"],
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    Allowed {
        name: "LARP_TEXTURE_DETAIL",
        place: Place::Variable,
        values: Values::OneOf(TEXTURE_DETAILS),
        harmless: PICTURE,
        f10: Some(F10 {
            key: "texture_detail",
            label: "Texture detail",
            heading: Heading::UpscalingDetail,
            choices: TEXTURE_DETAILS,
            default: DefaultValue::Choice("full"),
            next_start: false,
            saved: Destination::Picture,
            numbers: Numbers::Series { first: 0.0 },
        }),
    },
    option(
        "draw_scale",
        "Draw distance",
        Heading::UpscalingDetail,
        &[
            "20%", "25%", "30%", "35%", "40%", "45%", "50%", "55%", "60%", "65%", "70%", "75%",
            "80%", "85%", "90%", "95%", "100%", "105%", "110%", "115%", "120%", "125%", "130%",
            "135%", "140%", "145%", "150%",
        ],
        DefaultValue::Choice("100%"),
        false,
        Destination::Picture,
    ),
    option_with_numbers(
        "shadow_sharpness",
        "Shadow sharpness",
        Heading::UpscalingDetail,
        &[
            "off", "5%", "10%", "15%", "20%", "25%", "30%", "35%", "40%", "45%", "50%", "55%",
            "60%", "65%", "70%", "75%", "80%", "85%", "90%", "95%", "100%",
        ],
        DefaultValue::Choice("off"),
        false,
        Destination::Picture,
        Numbers::Values(SHADOW_SHARPNESS_VALUES),
    ),
    option(
        "lamp_contact_shadows",
        "Contact shadows of lamps",
        Heading::UpscalingDetail,
        &["1", "auto", "0"],
        DefaultValue::Choice("1"),
        true,
        Destination::MenuStyle,
    ),
    Allowed {
        name: "LARP_FRAME_GENERATION",
        place: Place::Variable,
        values: Values::OneOf(FRAME_GENERATIONS),
        harmless: FRAMES,
        f10: Some(F10 {
            key: "frame_generation",
            label: "Frame generation",
            heading: Heading::FramesFrameGeneration,
            choices: FRAME_GENERATIONS,
            default: DefaultValue::Choice("off"),
            next_start: false,
            saved: Destination::Picture,
            numbers: Numbers::Series { first: 0.0 },
        }),
    },
    Allowed {
        name: "LARP_FRAME_GENERATOR",
        place: Place::Variable,
        // `ditto` is missing for the same reason as `dittosr`.
        values: Values::OneOf(FRAME_GENERATORS),
        harmless: "picks between the generators larp ships, and names none of their files",
        f10: Some(F10 {
            key: "frame_generator",
            label: "Frame generator",
            heading: Heading::FramesFrameGeneration,
            choices: FRAME_GENERATORS,
            default: DefaultValue::Dynamic,
            next_start: false,
            saved: Destination::Picture,
            numbers: Numbers::Values(FRAME_GENERATOR_VALUES),
        }),
    },
    option(
        "fg_backend",
        "Frame generation pacing",
        Heading::FramesFrameGeneration,
        &["auto", "ngx", "streamline"],
        DefaultValue::Choice("auto"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "mfg_unlocker",
        "MFG Unlocker",
        Heading::FramesCompatibilityMods,
        &["auto", "1", "0"],
        DefaultValue::Choice("auto"),
        true,
        Destination::MenuStyle,
    ),
    Allowed {
        name: "LARP_REFLEX",
        place: Place::Variable,
        values: Values::OneOf(REFLEXES),
        harmless: FRAMES,
        f10: Some(F10 {
            key: "reflex",
            label: "NVIDIA Reflex",
            heading: Heading::FramesLatency,
            choices: REFLEXES,
            default: DefaultValue::Choice("on"),
            next_start: false,
            saved: Destination::Picture,
            numbers: Numbers::Series { first: 0.0 },
        }),
    },
    option(
        "antilag2",
        "AMD Anti-Lag 2",
        Heading::FramesLatency,
        &["off", "on"],
        DefaultValue::Choice("off"),
        false,
        Destination::Picture,
    ),
    option(
        "motion_blur",
        "Motion blur",
        Heading::FramesMotionBlur,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    option(
        "motion_blur_limit",
        "Motion blur limit",
        Heading::FramesMotionBlur,
        &[
            "4", "6", "8", "10", "12", "14", "16", "18", "20", "22", "24", "26", "28", "30", "32",
        ],
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    option(
        "motion_blur_scale",
        "Motion blur scale",
        Heading::FramesMotionBlur,
        &[
            "0.05", "0.1", "0.15", "0.2", "0.25", "0.3", "0.35", "0.4", "0.45", "0.5", "0.55",
            "0.6", "0.65", "0.7", "0.75", "0.8", "0.85", "0.9", "0.95", "1", "1.05", "1.1", "1.15",
            "1.2", "1.25", "1.3", "1.35", "1.4", "1.45", "1.5", "1.55", "1.6", "1.65", "1.7",
            "1.75", "1.8", "1.85", "1.9", "1.95", "2",
        ],
        DefaultValue::Dynamic,
        false,
        Destination::Picture,
    ),
    option(
        "global_illumination_quality",
        "Global illumination quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "lighting_quality",
        "Lighting quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "mirror_quality",
        "Mirror quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "particle_quality",
        "Particle quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "reflection_quality",
        "Reflection quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "subsurface_scatter_quality",
        "Subsurface scattering",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "tessellation",
        "Tessellation",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "alpha_transmission",
        "Light through thin surfaces",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "bvh_quality",
        "Ray-tracing structure quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        true,
        Destination::Untested,
    ),
    option(
        "damage_models_enabled",
        "Damage models",
        Heading::Quality,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "decal_quality",
        "Decal quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "deepsurface_quality",
        "Deep surface quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "fur_display_quality",
        "Fur display quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "hair_gpu_memory_budget",
        "Hair memory budget",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "hair_simulation_quality",
        "Hair simulation quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "lens_flares_screen_res_div_exponent",
        "Lens flare resolution shift",
        Heading::Quality,
        &["0", "1", "2", "3", "4"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "pom_quality",
        "Parallax occlusion quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "ssro_sample_count",
        "Screen-space samples",
        Heading::Quality,
        &["1", "2", "4", "8"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "transfer_queues_enabled",
        "Transfer queues",
        Heading::Quality,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "tree_quality",
        "Tree quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "tree_tessellation_enabled",
        "Tree tessellation",
        Heading::Quality,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "imposter_quality",
        "Imposter quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "vehicle_hd_count",
        "High-detail vehicles",
        Heading::Quality,
        &["0", "1", "2", "3", "4", "5", "6", "7", "8"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "map_msaa",
        "Map multisampling",
        Heading::Quality,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "vrs_enabled",
        "Variable-rate shading",
        Heading::Quality,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "timecycle_quality",
        "Time-of-day quality",
        Heading::Quality,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "directional_shadow_quality",
        "Sun shadow quality",
        Heading::Shadows,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "local_shadow_quality",
        "Local shadow quality",
        Heading::Shadows,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "lamp_shadow_reach",
        "Shadow reach of lamps",
        Heading::Shadows,
        &["1", "1.5", "2", "2.5"],
        DefaultValue::Choice("1"),
        true,
        Destination::MenuStyle,
    ),
    option(
        "directional_screen_space_shadow_quality",
        "Sun screen-space shadows",
        Heading::Shadows,
        &["0", "1", "2", "3"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "rt_directional_shadows",
        "Ray-traced sun shadows",
        Heading::Shadows,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "rt_local_shadows",
        "Ray-traced local shadows",
        Heading::Shadows,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        true,
        Destination::Untested,
    ),
    option(
        "rt_lod_light_shadows",
        "Ray-traced distant lights",
        Heading::Shadows,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "rt_dynamic_shadows",
        "Ray-traced moving shadows",
        Heading::Shadows,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "shadow_alpha_shadow_quality",
        "See-through shadow quality",
        Heading::Shadows,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "shadow_alpha_tinted_shadows",
        "Tinted see-through shadows",
        Heading::Shadows,
        &["off", "on"],
        DefaultValue::Dynamic,
        true,
        Destination::Untested,
    ),
    option(
        "shadow_grass_shadows",
        "Grass shadows",
        Heading::Shadows,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "shadow_long_shadows",
        "Long shadows",
        Heading::Shadows,
        &["off", "on"],
        DefaultValue::Dynamic,
        true,
        Destination::Untested,
    ),
    option(
        "shadow_particle_shadows",
        "Particle shadows",
        Heading::Shadows,
        &["off", "on"],
        DefaultValue::Dynamic,
        true,
        Destination::Untested,
    ),
    option(
        "shadow_soft_shadows",
        "Soft shadows",
        Heading::Shadows,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "world_height_shadow_quality",
        "Height-map shadow quality",
        Heading::Shadows,
        &["0", "1", "2", "3"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "decoration_texture_shift",
        "Decoration texture shift",
        Heading::Textures,
        &["0", "1", "2", "3"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "grass_lod",
        "Grass detail distance",
        Heading::Textures,
        DISTANCE_SCALES,
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "object_detail_distance",
        "Object detail distance",
        Heading::Textures,
        DISTANCE_SCALES,
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_all",
        "Texture distance, all",
        Heading::Textures,
        DISTANCE_SCALES,
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_high_mat",
        "Texture distance, high mat.",
        Heading::Textures,
        &["0.0625", "0.125", "0.1875", "0.25", "0.375", "0.5", "1"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_medium_mat",
        "Texture distance, medium mat.",
        Heading::Textures,
        &["0.125", "0.25", "0.375", "0.5", "0.75", "1", "2"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_low_mat",
        "Texture distance, low mat.",
        Heading::Textures,
        DISTANCE_SCALES,
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_buildings",
        "Texture distance, buildings",
        Heading::Textures,
        DISTANCE_SCALES,
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_objects",
        "Texture distance, objects",
        Heading::Textures,
        DISTANCE_SCALES,
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_hd_models",
        "Texture distance, HD models",
        Heading::Textures,
        DISTANCE_SCALES,
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_lone_hd",
        "Texture distance, lone HD",
        Heading::Textures,
        DISTANCE_SCALES,
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_distant",
        "Texture distance, distant",
        Heading::Textures,
        &["0.5", "1", "1.5", "2", "3", "4", "8"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_far_1",
        "Texture distance, far 1",
        Heading::Textures,
        &["1", "2", "3", "4", "6", "8", "16"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_far_2",
        "Texture distance, far 2",
        Heading::Textures,
        &["2", "4", "6", "8", "12", "16", "32"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_far_3",
        "Texture distance, far 3",
        Heading::Textures,
        &["4", "8", "12", "16", "24", "32", "64"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_distance_far_4",
        "Texture distance, far 4",
        Heading::Textures,
        &["8", "16", "24", "32", "48", "64", "128"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "small_cull_threshold",
        "Small object cull size",
        Heading::Textures,
        &[
            "0", "0.25", "0.5", "0.75", "1", "1.25", "1.5", "1.75", "2", "2.25", "2.5", "2.75",
            "3", "3.25", "3.5", "3.75", "4",
        ],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_upgrades_a_frame",
        "Texture upgrades a frame",
        Heading::Textures,
        &[
            "1", "2", "3", "4", "5", "10", "15", "20", "25", "30", "35", "40",
        ],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_streaming_quality",
        "Texture streaming quality",
        Heading::Textures,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "people_texture_limit",
        "People texture limit",
        Heading::Textures,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "people_props_texture_limit",
        "People props texture limit",
        Heading::Textures,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "vehicle_lod_bias",
        "Vehicle detail bias",
        Heading::Textures,
        &[
            "-1", "-0.9", "-0.8", "-0.7", "-0.6", "-0.5", "-0.4", "-0.3", "-0.2", "-0.1", "0",
            "0.1", "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1",
        ],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "vehicle_texture_limit",
        "Vehicle texture limit",
        Heading::Textures,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "weapon_texture_limit",
        "Weapon texture limit",
        Heading::Textures,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "texture_level_bias",
        "Texture level bias",
        Heading::Textures,
        &[
            "-2", "-1.9", "-1.8", "-1.7", "-1.6", "-1.5", "-1.4", "-1.3", "-1.2", "-1.1", "-1",
            "-0.9", "-0.8", "-0.7", "-0.6", "-0.5", "-0.4", "-0.3", "-0.2", "-0.1", "0", "0.1",
            "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1",
        ],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "volumetrics_quality",
        "Volumetrics quality",
        Heading::WaterAndVolumetrics,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "water_quality",
        "Water quality",
        Heading::WaterAndVolumetrics,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "volumetrics_lighting_quality",
        "Volumetric lighting quality",
        Heading::WaterAndVolumetrics,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "volumetrics_raymarch_resolution_unclamped",
        "Volumetric full resolution",
        Heading::WaterAndVolumetrics,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "water_lighting_quality",
        "Water lighting quality",
        Heading::WaterAndVolumetrics,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "water_reflection_res_x",
        "Water reflection width",
        Heading::WaterAndVolumetrics,
        &["256", "512", "1024", "2048"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "water_reflection_res_y",
        "Water reflection height",
        Heading::WaterAndVolumetrics,
        &["128", "256", "512", "1024"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "water_reflection_ssr",
        "Water screen-space reflection",
        Heading::WaterAndVolumetrics,
        &["off", "on"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "water_simulation_quality",
        "Water simulation quality",
        Heading::WaterAndVolumetrics,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "water_surface_wave_sim_quality",
        "Water wave simulation",
        Heading::WaterAndVolumetrics,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    option(
        "water_tessellation_quality",
        "Water tessellation",
        Heading::WaterAndVolumetrics,
        &["low", "medium", "high", "ultra"],
        DefaultValue::Dynamic,
        false,
        Destination::Untested,
    ),
    variable(
        "LARP_DLSS_PRESET",
        // NVIDIA's header marks the other letters as removed or deprecated.
        Values::OneOf(&["J", "K", "L", "M"]),
        PICTURE,
    ),
    variable(
        "LARP_PRELOAD_THREADS",
        // larp caps its own count at 4 on 16 GB of RAM; a count set here is not capped, and each
        // worker takes about 0.5 GB.
        Values::Whole { least: 1, most: 4 },
        SHADERS,
    ),
    variable("LARP_KEEP_DRAWN_PIPELINES", SWITCH, SHADERS),
    variable("LARP_KEEP_WORLD_LOAD", SWITCH, SHADERS),
    variable(
        "LARP_PIPELINE_WAIT_MS",
        // larp takes any number; a wait longer than this would only be a frozen picture.
        Values::Whole {
            least: 0,
            most: 100,
        },
        SHADERS,
    ),
    variable(
        "LARP_PIPELINE_BLOBS",
        SWITCH,
        "switches larp's own shader cache on or off, never where it lies",
    ),
    variable(
        "LARP_KEPT_MIPS_MB",
        Values::Whole {
            least: 0,
            most: 4096,
        },
        MEMORY,
    ),
    variable("LARP_AMD_GLASS_PREPASS", SWITCH, PICTURE),
    // `0` leaves out the performance options that larp turns on by itself since v1.4.0: its own
    // advice against wrong pictures.
    variable("LARP_FAST_DEFAULTS", SWITCH, PICTURE),
    // `1` is larp's own help for Radeon RX 7000 cards that hang under Windows.
    variable("LARP_KILLS_BY_DEPTH", SWITCH, PICTURE),
    variable(
        "LARP_GUARD_HOT",
        Values::Whole {
            least: 0,
            most: 10_000,
        },
        DRIVER,
    ),
    variable(
        "LARP_WAIT_SPIN_US",
        Values::Whole {
            least: 0,
            most: 200,
        },
        FRAMES,
    ),
    variable(
        "LARP_TITLE_WATCHDOG",
        Values::OneOf(&["0"]),
        "keeps the game from ending itself while it stands still; Stop still ends it",
    ),
    variable("RADV_DEBUG", Values::OneOf(&["bvh4"]), DRIVER),
    variable(
        "RADV_EXPERIMENTAL",
        Values::OneOf(&["transfer_queue"]),
        DRIVER,
    ),
    variable(
        "radv_disable_dcc_stores",
        Values::OneOf(&["false", "true"]),
        DRIVER,
    ),
    variable("PROTON_NO_NTSYNC", SWITCH, FRAMES),
    variable("PROTON_ENABLE_HDR", SWITCH, PICTURE),
    variable("PROTON_FORCE_HDR", SWITCH, PICTURE),
    variable("PROTON_NO_WM_DECORATION", SWITCH, WINDOW),
    variable("WAYLANDDRV_RAWINPUT", SWITCH, WINDOW),
    variable(
        "PROTON_LOG",
        Values::Pathless,
        "writes Proton's debug log to $HOME, the game's own folder in the sandbox, and changes \
         nothing else",
    ),
    variable(
        "PROTON_FSR4_INDICATOR",
        SWITCH,
        "draws FSR's upscaling and frame-generation watermarks over the picture and changes \
         nothing else",
    ),
    variable(
        "PROTON_DLSS_INDICATOR",
        SWITCH,
        "draws the DLSS indicator over the picture through DXVK-NVAPI and changes nothing else",
    ),
    variable(
        "DXVK_HUD",
        Values::Pathless,
        "draws DXVK's frame rate and stat counters over the picture and writes nothing",
    ),
    variable(
        "DXVK_LOG_LEVEL",
        Values::OneOf(&["none", "error", "warn", "info", "debug"]),
        "sets how much DXVK writes to the run log and changes nothing else",
    ),
    variable(
        "DXVK_DEBUG",
        Values::OneOf(&["capture", "hang", "markers", "validation"]),
        "turns on DXVK's capture, hang, marker or validation debugging and changes nothing else",
    ),
    variable(
        "VKD3D_DEBUG",
        VKD3D_LEVELS,
        "sets how much vkd3d-proton writes to the run log and changes nothing else",
    ),
    variable(
        "VKD3D_SHADER_DEBUG",
        VKD3D_LEVELS,
        "sets how much vkd3d-proton's shader compilers write to the run log and changes nothing \
         else",
    ),
    variable(
        "VKD3D_DISABLE_EXTENSIONS",
        // The one value larp's docs give, against clothes stretched into spikes on NVIDIA's
        // driver; another would hide an extension nobody checked.
        Values::OneOf(&["VK_NV_raw_access_chains"]),
        "hides one Vulkan extension of NVIDIA's from vkd3d-proton, which then draws without it, \
         and changes nothing else",
    ),
    variable(
        "WINEDEBUG",
        Values::Pathless,
        "sets which Wine debug channels write to the run log and changes nothing else",
    ),
];

/// What larp's own parser takes, in MiB.
const BUDGET: Values = Values::Whole {
    least: 1,
    most: 1_048_576,
};

/// One F10 option saved in larp's own files: its name is larp's key. Its `settings.ini` numbers are
/// larp's for an on/off switch and the quality levels, or its choices' own text numbers for the
/// rest; [`series_option`] names the series larp counts itself.
const fn option(
    key: &'static str,
    label: &'static str,
    heading: Heading,
    choices: &'static [&'static str],
    default: DefaultValue,
    next_start: bool,
    saved: Destination,
) -> Allowed {
    option_with_numbers(
        key,
        label,
        heading,
        choices,
        default,
        next_start,
        saved,
        numbers_for(choices),
    )
}

/// An F10 option whose `settings.ini` choices larp counts from `first`, one apart: the language
/// codes, the render scales, the detail levels and the like.
#[expect(
    clippy::too_many_arguments,
    reason = "one argument per field of the table row and its first number"
)]
const fn series_option(
    key: &'static str,
    label: &'static str,
    heading: Heading,
    choices: &'static [&'static str],
    default: DefaultValue,
    next_start: bool,
    saved: Destination,
    first: f64,
) -> Allowed {
    option_with_numbers(
        key,
        label,
        heading,
        choices,
        default,
        next_start,
        saved,
        Numbers::Series { first },
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "one argument per field of the table row"
)]
const fn option_with_numbers(
    key: &'static str,
    label: &'static str,
    heading: Heading,
    choices: &'static [&'static str],
    default: DefaultValue,
    next_start: bool,
    saved: Destination,
    numbers: Numbers,
) -> Allowed {
    Allowed {
        name: key,
        place: Place::File,
        values: Values::OneOf(choices),
        harmless: harmless(heading),
        f10: Some(F10 {
            key,
            label,
            heading,
            choices,
            default,
            next_start,
            saved,
            numbers,
        }),
    }
}

/// larp's numbers for the choice sets every option with them shares: an on/off switch and the
/// four quality levels are numbered from 0 in the order of the choices; everything else matches a
/// number to its choice's own text ([`Numbers::Text`]).
const fn numbers_for(choices: &[&str]) -> Numbers {
    if same_choices(choices, &["off", "on"])
        || same_choices(choices, &["low", "medium", "high", "ultra"])
    {
        Numbers::Series { first: 0.0 }
    } else {
        Numbers::Text
    }
}

const fn same_choices(one: &[&str], other: &[&str]) -> bool {
    if one.len() != other.len() {
        return false;
    }
    let mut at = 0;
    while at < one.len() {
        if !same_text(one[at], other[at]) {
            return false;
        }
        at += 1;
    }
    true
}

const fn same_text(one: &str, other: &str) -> bool {
    let (one, other) = (one.as_bytes(), other.as_bytes());
    if one.len() != other.len() {
        return false;
    }
    let mut at = 0;
    while at < one.len() {
        if one[at] != other[at] {
            return false;
        }
        at += 1;
    }
    true
}

const fn harmless(heading: Heading) -> &'static str {
    match heading {
        Heading::DisplayOutput
        | Heading::DisplayPicture
        | Heading::DisplayHdr
        | Heading::DisplayScreenEffects
        | Heading::DisplayFieldOfView
        | Heading::DisplayLanguage
        | Heading::DisplayWeather
        | Heading::DisplayMenu
        | Heading::DisplayOther
        | Heading::UpscalingUpscaler
        | Heading::UpscalingDetail
        | Heading::Quality
        | Heading::Shadows
        | Heading::Textures
        | Heading::WaterAndVolumetrics => PICTURE,
        Heading::ControlsMouse
        | Heading::ControlsCamera
        | Heading::ControlsVehicle
        | Heading::ControlsController
        | Heading::ControlsClassic => CONTROLS,
        Heading::HudOnScreen | Heading::HudPanels | Heading::HudSmallPanel => HUD,
        Heading::MemoryBudgets => MEMORY_SETTING,
        Heading::FramesFrameGeneration
        | Heading::FramesCompatibilityMods
        | Heading::FramesLatency
        | Heading::FramesMotionBlur => FRAMES,
    }
}

const fn variable(name: &'static str, values: Values, harmless: &'static str) -> Allowed {
    Allowed {
        name,
        place: Place::Variable,
        values,
        harmless,
        f10: None,
    }
}

/// The three lists SixStar refuses by: the variables a start may give the game, the table of
/// larp's settings, and Proton builds. One switch in the settings turns all three off; no other
/// code reads [`Settings::lists_off`]. The manifest's signature and serial and every download's
/// size and SHA-256 never ask it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Overrides {
    lists_off: bool,
    /// The engine of the start, whose own variables its game may be given.
    engine: Engine,
}

impl Overrides {
    /// The lists as `settings` puts them.
    pub fn of(settings: &Settings) -> Self {
        Self::from_switch(settings.lists_off)
    }

    /// The lists as they are with no switch set: every refusal as before.
    pub fn strict() -> Self {
        Self::default()
    }

    /// The lists as the window's view knows them before it reads the settings: only the switch.
    pub(crate) fn from_switch(lists_off: bool) -> Self {
        Self {
            lists_off,
            engine: Engine::Larp,
        }
    }

    /// These lists for a start of `engine`.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn with_engine(self, engine: Engine) -> Self {
        Self { engine, ..self }
    }

    /// Whether the switch is on.
    pub fn lists_off(self) -> bool {
        self.lists_off
    }

    /// The variables list: whether a start may give the game a variable named `name`, for the
    /// names the start's environment carries — SixStar's own and the person's typed ones alike.
    pub fn may_be_given(self, name: &OsStr) -> bool {
        crate::engine::host_environment::listed(name, self.engine)
            || (self.lists_off && Self::variable_name_fault(name).is_none())
    }

    /// The variables list's answer for a name the person typed on the Proton page. With the
    /// switch on, any name the system can store crosses unless SixStar itself gives the game
    /// that name, whose own value stands; with it off, a name off the table is refused.
    pub fn variable(self, name: &OsStr) -> Variable {
        if !self.lists_off || Self::variable_name_fault(name).is_some() {
            return Variable::Refused;
        }
        if self.taken_by_sixstar(name) {
            Variable::Taken
        } else {
            Variable::Allowed
        }
    }

    /// Why the system cannot store a typed variable name, or `None` when it can: not empty, at
    /// most 256 characters, no `=` and no control character.
    pub fn variable_name_fault(name: &OsStr) -> Option<Fault> {
        let bytes = name.as_encoded_bytes();
        if bytes.is_empty() {
            return Some(Fault::Empty {
                field: "variable name",
            });
        }
        if name_has_control(name) {
            return Some(Fault::Hidden {
                field: "variable name",
            });
        }
        let length = name_len(name);
        if length > NAME_LIMIT {
            return Some(Fault::TooLong {
                field: "variable name",
                length,
                limit: NAME_LIMIT,
            });
        }
        if bytes.contains(&b'=') {
            return Some(Fault::Word {
                field: "variable name",
                text: excerpt(&name.to_string_lossy()),
            });
        }
        None
    }

    /// Why a typed variable value is refused, or `None` when the switch lets it through: at most
    /// 4096 characters and no control character.
    pub fn variable_value_fault(value: &str) -> Option<Fault> {
        if value.chars().any(char::is_control) {
            return Some(Fault::Hidden {
                field: "variable value",
            });
        }
        let length = value.chars().count();
        if length > VALUE_LIMIT {
            return Some(Fault::TooLong {
                field: "variable value",
                length,
                limit: VALUE_LIMIT,
            });
        }
        None
    }

    /// Whether SixStar itself gives the game a variable named `name` — for its sandbox, its
    /// sound, Proton's paths or its data folder — so its own value stands over a typed one. Letter
    /// case is ignored on every system: Wine and Windows take the first variable of a name in any
    /// case.
    pub fn taken_by_sixstar(self, name: &OsStr) -> bool {
        layout_owned(name) || SIXSTAR_OWN.iter().any(|own| name.eq_ignore_ascii_case(own))
    }

    /// The lists' one answer for an entry the person typed on the Proton page. Every caller asks
    /// it: the start on each system, larp's files and the window's advice. A row larp keeps in its
    /// files is taken there only with the switch on, and `default`, which sets nothing, never.
    pub(crate) fn typed(self, name: &str, value: &str) -> Typed {
        if !self.lists_off {
            return match Setting::for_launch(name, value) {
                Ok(setting) => Typed::Row(setting),
                Err(why) => Typed::Refused(why),
            };
        }
        if let Some(allowed) = row_named(name) {
            return match self.row(allowed, value) {
                Ok(setting) if setting.is_default() => Typed::Refused(Fault::Value {
                    name: allowed.name,
                    value: excerpt(value),
                }),
                Ok(setting) => Typed::Row(setting),
                Err(why) => Typed::Refused(why),
            };
        }
        let variable = OsStr::new(name);
        if let Some(why) = Self::variable_name_fault(variable) {
            return Typed::Refused(why);
        }
        if self.taken_by_sixstar(variable) {
            return Typed::Taken;
        }
        match Self::variable_value_fault(value) {
            Some(why) => Typed::Refused(why),
            None => Typed::Variable,
        }
    }

    /// `setting` as these lists answer for it, which other lists may have let through.
    ///
    /// # Errors
    ///
    /// As [`Self::setting`].
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn recheck(self, setting: &Setting) -> Result<Setting, Fault> {
        match setting.custom() {
            Some((section, key)) => self.setting(key, setting.value(), Some(section)),
            None => self.setting(setting.name(), setting.value(), None),
        }
    }

    /// The settings table's answer for `name` and `value`. Without the switch, only a row of the
    /// table with a value it takes counts. With it on, a row keeps its place and takes any value
    /// without a hidden character, and a key the table lacks is let through for a section of
    /// larp's files with a key and value without hidden characters; `section` is the person's
    /// pick and is ignored for a row and for a name that already carries its `<section>/`.
    ///
    /// # Errors
    ///
    /// A [`Fault`] when the table does not know the name, a name the table lacks has no section
    /// of larp's files, or the name or value holds a character larp's files cannot carry.
    pub fn setting(
        self,
        name: &str,
        value: &str,
        section: Option<Destination>,
    ) -> Result<Setting, Fault> {
        if let Some(allowed) = ALLOWED.iter().find(|allowed| allowed.name == name) {
            return self.row(allowed, value);
        }
        if !self.lists_off {
            return Err(Fault::UnknownSetting(excerpt(name)));
        }
        let (picked, key) = match section {
            Some(section) => (Some(section), name),
            None => match split_custom(name) {
                Some((section, key)) => (Some(section), key),
                None => (None, name),
            },
        };
        let lookup = if section.is_some() { name } else { key };
        if let Some(allowed) = row_named(lookup) {
            return self.row(allowed, value);
        }
        let Some(section) = picked else {
            return Err(Fault::UnknownSetting(excerpt(name)));
        };
        custom(section, key, value)
    }

    fn row(self, allowed: &'static Allowed, value: &str) -> Result<Setting, Fault> {
        if allowed.takes(value) {
            return Ok(Setting::row(allowed, value));
        }
        if !self.lists_off {
            return Err(Fault::Value {
                name: allowed.name,
                value: excerpt(value),
            });
        }
        if hidden(value) {
            return Err(Fault::Value {
                name: allowed.name,
                value: excerpt(value),
            });
        }
        let length = value.chars().count();
        if length > VALUE_LIMIT {
            return Err(Fault::TooLong {
                field: "setting value",
                length,
                limit: VALUE_LIMIT,
            });
        }
        // Only Linux starts larp through a batch file.
        if cfg!(target_os = "linux")
            && allowed.place == Place::Argument
            && !stays_whole_in_the_batch_file(value)
        {
            return Err(Fault::Shape(format!(
                "the batch file that starts larp cannot hold the value of {}: {}",
                allowed.name,
                excerpt(value)
            )));
        }
        if allowed.place == Place::File
            && let Some(f10) = &allowed.f10
        {
            check_read_back(f10.saved, f10.key, value)?;
            // A table row is read back with the space around it trimmed, so a value with edge
            // spaces does not come back as typed.
            if value.trim() != value {
                return Err(not_read_back("setting value", value));
            }
        }
        Ok(Setting::row(allowed, value))
    }
}

/// What becomes of an entry the person typed on the Proton page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Typed {
    /// A row of the table, which goes where the row goes.
    Row(Setting),
    /// A variable the table lacks, given to the game as typed.
    Variable,
    /// SixStar itself gives the game this name: its own value stands.
    Taken,
    /// Left out of the start, for this reason.
    Refused(Fault),
}

/// What the variables list says about a name the person typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variable {
    /// The game may be given it as typed.
    Allowed,
    /// SixStar itself gives the game this name: its own value stands and the typed one is left
    /// out.
    Taken,
    /// The list refuses it, or the system cannot store the name.
    Refused,
}

/// What the lists let through with the switch on, for `print-start`, the run log and the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LetThrough {
    /// Typed variables given to the game, by name.
    pub variables: Vec<String>,
    /// Typed variables left out because SixStar itself gives the game that name.
    pub taken: Vec<String>,
    /// Settings the table would have refused that reach larp's files, by stored name.
    pub settings: Vec<String>,
    /// An installed Proton the Proton list would have refused, tried as it is.
    pub proton: Option<PathBuf>,
}

impl LetThrough {
    /// Whether the switch let nothing through and took nothing.
    pub fn is_empty(&self) -> bool {
        self.variables.is_empty()
            && self.taken.is_empty()
            && self.settings.is_empty()
            && self.proton.is_none()
    }
}

impl fmt::Display for LetThrough {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("nothing");
        }
        let mut parts: Vec<String> = Vec::new();
        let names = |names: &[String]| {
            names
                .iter()
                .map(|name| escaped(name))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if !self.variables.is_empty() {
            parts.push(format!("variables {}", names(&self.variables)));
        }
        if !self.taken.is_empty() {
            parts.push(format!("taken by SixStar {}", names(&self.taken)));
        }
        if !self.settings.is_empty() {
            parts.push(format!("settings {}", names(&self.settings)));
        }
        if let Some(proton) = &self.proton {
            parts.push(format!(
                "older Proton {}",
                escaped(&proton.display().to_string())
            ));
        }
        f.write_str(&parts.join("; "))
    }
}

/// `text` with control characters escaped, so a name cannot break the line it is printed on.
pub(crate) fn escaped(text: &str) -> String {
    if !text.chars().any(char::is_control) {
        return text.to_owned();
    }
    text.chars()
        .flat_map(|character| {
            if character.is_control() {
                character.escape_default().collect::<Vec<_>>()
            } else {
                vec![character]
            }
        })
        .collect()
}

/// The variables SixStar itself gives the game beside its sandbox's layout and its sound
/// ([`crate::engine::host_environment::layout_owned`]): Proton's paths and its data folder. A typed
/// variable of one of these names is left out; SixStar's value stands. No row of the table stands
/// here: what the table allows is the person's to set with the lists on and off alike.
const SIXSTAR_OWN: [&str; 36] = [
    // umu's and Proton's paths, and the switches SixStar sets for them.
    "GAMEID",
    "PROTONPATH",
    "WINEPREFIX",
    "UMU_FOLDERS_PATH",
    "UMU_RUNTIME_UPDATE",
    "PROTON_ENABLE_WAYLAND",
    "DXVK_HDR",
    "VKD3D_CONFIG",
    "PRESSURE_VESSEL_FILESYSTEMS_RW",
    "PRESSURE_VESSEL_FILESYSTEMS_RO",
    "AMD_VULKAN_ICD",
    "PROTON_FSR4_UPGRADE",
    "LARP_FSR_PATH",
    "PROTON_FORCE_NVAPI",
    "__GL_SHADER_DISK_CACHE",
    "__GL_SHADER_DISK_CACHE_SKIP_CLEANUP",
    "__GL_SHADER_DISK_CACHE_SIZE",
    "__GL_SHADER_DISK_CACHE_PATH",
    "LARP_DLSS_PATH",
    "DXVK_FILTER_DEVICE_UUID",
    "LARP_TRAINER",
    "LARP_D3D12_DRED",
    "LARP_SAFE_MODE",
    // The data folder.
    "LARP_DATA_DIR",
    "LARP_CACHE_DIR",
    "LARP_CONTROLS_INI",
    "LARP_SHADER_REPLACE",
    "LARP_DSTORAGE_WORKERS",
    "LARP_DSTORAGE_STAGING_MB",
    "LARP_DSTORAGE_CACHE_GB",
    // The start's own paths, its route file and the run marker.
    "SIXSTAR_LARP",
    "SIXSTAR_GAME",
    "SIXSTAR_LOG",
    "SIXSTAR_RUN",
    "LARP_INPUT_SCRIPT",
    // `cmd` puts a variable of this name in place of larp's exit code in the batch file.
    "ERRORLEVEL",
];

/// Whether `cmd` hands larp exactly `value` from between the quotes of the batch file's line: a
/// quote ends them, `%` expands or goes, a backslash at the end takes the closing quote into the
/// argument, and a character beyond ASCII is read in a code page of `cmd`'s own.
fn stays_whole_in_the_batch_file(value: &str) -> bool {
    value.is_ascii() && !value.contains(['"', '%']) && !value.ends_with('\\')
}

/// The keys larp keeps under `[layer]`, its `LAYER_KEYS` at v1.3.1. The file larp writes ends with
/// that section and larp takes a key's last line, so a line elsewhere would never count.
const LAYER_KEYS: [&str; 2] = ["pipeline_cache_dir", "keep_graphics_pipelines"];

/// A key the table lacks, in one of larp's files: its key must be one larp's file can hold on a
/// line of its own and read back as typed, and its value may hold no hidden character, at most
/// 4096 characters, and read back as typed.
fn custom(section: Destination, key: &str, value: &str) -> Result<Setting, Fault> {
    validate_custom(section, key, value)?;
    Ok(Setting {
        allowed: None,
        section: Some(section),
        name: Setting::custom_name(section, key),
        value: value.to_owned(),
    })
}

/// Whether a custom line in `section` would read back through larp's own reader of its file as
/// exactly `key` and `value`: used for recorded values a person kept, which are left alone.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn custom_valid(section: Destination, key: &str, value: &str) -> bool {
    validate_custom(section, key, value).is_ok()
}

fn validate_custom(section: Destination, key: &str, value: &str) -> Result<(), Fault> {
    if key.is_empty() {
        return Err(Fault::Word {
            field: "setting",
            text: excerpt(key),
        });
    }
    if hidden(key) {
        return Err(Fault::Hidden {
            field: "setting name",
        });
    }
    let key_length = key.chars().count();
    if key_length > NAME_LIMIT {
        return Err(Fault::TooLong {
            field: "setting name",
            length: key_length,
            limit: NAME_LIMIT,
        });
    }
    if key != key.trim()
        || key.contains('=')
        || key.contains([';', '#'])
        || key.starts_with(['[', ';', '#'])
    {
        return Err(Fault::Word {
            field: "setting",
            text: excerpt(key),
        });
    }
    if section != Destination::Layer && LAYER_KEYS.contains(&key) {
        return Err(Fault::Shape(format!("larp keeps {key} under [layer] only")));
    }
    if hidden(value) {
        return Err(Fault::Hidden {
            field: "setting value",
        });
    }
    let value_length = value.chars().count();
    if value_length > VALUE_LIMIT {
        return Err(Fault::TooLong {
            field: "setting value",
            length: value_length,
            limit: VALUE_LIMIT,
        });
    }
    check_read_back(section, key, value)
}

/// The text a custom line gives `value` in `section`'s file: quoted in `settings.ini` when plain
/// would not read back as itself, raw in the other two files.
pub(crate) fn custom_text(destination: Destination, value: &str) -> String {
    if destination.in_settings()
        && (value.contains([';', '#']) || value.trim() != value || value.starts_with('"'))
    {
        format!("\"{value}\"")
    } else {
        value.to_owned()
    }
}

/// Whether `key = value` as written for `section`'s file is read back by larp's reader as exactly
/// that key and value; a key or value that does not come back is refused with its reason.
fn check_read_back(destination: Destination, key: &str, value: &str) -> Result<(), Fault> {
    let line = format!("{key} = {}", custom_text(destination, value));
    let Some((read_key, read_value)) = read_line(destination, line.as_bytes()) else {
        return Err(not_read_back("setting value", value));
    };
    if read_key != key {
        return Err(not_read_back("setting name", key));
    }
    if read_value != value {
        return Err(not_read_back("setting value", value));
    }
    Ok(())
}

fn not_read_back(field: &'static str, text: &str) -> Fault {
    Fault::Shape(format!(
        "the {field} does not read back from larp's file as typed: {}",
        excerpt(text)
    ))
}

/// The key and value larp's own reader of `destination`'s file takes from `line`: `settings.ini`
/// splits at `=`, cuts a comment at `;` or `#`, reads a quoted value up to its closing quote
/// before a comment or the end, and trims a plain value; `menu_style.ini` trims both and drops an
/// empty value; `controls.ini` cuts at `;` or `#`, lowercases the key and trims the value.
fn read_line(destination: Destination, line: &[u8]) -> Option<(String, String)> {
    match destination {
        Destination::Picture | Destination::Untested | Destination::Layer => {
            read_settings_line(line)
        }
        Destination::MenuStyle => read_menu_line(line),
        Destination::Controls => read_controls_line(line),
    }
}

fn read_settings_line(line: &[u8]) -> Option<(String, String)> {
    let trimmed = trim_bytes(line);
    if trimmed.is_empty() || matches!(trimmed[0], b';' | b'#' | b'[') {
        return None;
    }
    let eq = trimmed.iter().position(|&byte| byte == b'=')?;
    let key = trim_bytes(&trimmed[..eq]);
    if key.is_empty() {
        return None;
    }
    let area = &trimmed[eq + 1..];
    let mut start = 0;
    while start < area.len() && is_space(area[start]) {
        start += 1;
    }
    let value = if start < area.len() && area[start] == b'"' {
        let rest = &area[start + 1..];
        let mut end = None;
        for (at, &byte) in rest.iter().enumerate() {
            if byte == b'"' {
                let mut next = at + 1;
                while next < rest.len() && is_space(rest[next]) {
                    next += 1;
                }
                if next < rest.len() && (rest[next] == b';' || rest[next] == b'#') {
                    end = Some(at);
                    break;
                }
            }
        }
        if end.is_none()
            && let Some(at) = rest.iter().rposition(|&byte| byte == b'"')
            && rest[at + 1..].iter().all(|&byte| is_space(byte))
        {
            end = Some(at);
        }
        match end {
            Some(end) => &rest[..end],
            None => split_raw_value(area, start),
        }
    } else {
        split_raw_value(area, start)
    };
    Some((
        String::from_utf8_lossy(key).into_owned(),
        String::from_utf8_lossy(value).into_owned(),
    ))
}

fn split_raw_value(area: &[u8], start: usize) -> &[u8] {
    let comment = area.iter().position(|&byte| byte == b';' || byte == b'#');
    let mut end = comment.unwrap_or(area.len());
    while end > start && is_space(area[end - 1]) {
        end -= 1;
    }
    &area[start..end]
}

fn read_menu_line(line: &[u8]) -> Option<(String, String)> {
    let eq = line.iter().position(|&byte| byte == b'=')?;
    let key = trim_bytes(&line[..eq]);
    if key.is_empty() {
        return None;
    }
    let area = &line[eq + 1..];
    let (start, end) = trim_bytes_range(area);
    if start >= end {
        return None;
    }
    Some((
        String::from_utf8_lossy(key).into_owned(),
        String::from_utf8_lossy(&area[start..end]).into_owned(),
    ))
}

fn read_controls_line(line: &[u8]) -> Option<(String, String)> {
    let code_end = line
        .iter()
        .position(|&byte| byte == b';' || byte == b'#')
        .unwrap_or(line.len());
    let code = &line[..code_end];
    let (start, end) = trim_bytes_range(code);
    if start >= end || code[start] == b'[' {
        return None;
    }
    let eq = (start..end).find(|&at| code[at] == b'=')?;
    let key = trim_bytes(&code[start..eq]);
    if key.is_empty() {
        return None;
    }
    let key = String::from_utf8_lossy(key)
        .trim_start_matches('\u{FEFF}')
        .to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    let area = &code[eq + 1..end];
    let (value_start, value_end) = trim_bytes_range(area);
    let value = if value_start < value_end {
        &area[value_start..value_end]
    } else {
        &[][..]
    };
    Some((key, String::from_utf8_lossy(value).into_owned()))
}

fn trim_bytes(units: &[u8]) -> &[u8] {
    let (start, end) = trim_bytes_range(units);
    &units[start..end]
}

fn trim_bytes_range(units: &[u8]) -> (usize, usize) {
    let mut start = 0;
    let mut end = units.len();
    while start < end && is_space(units[start]) {
        start += 1;
    }
    while end > start && is_space(units[end - 1]) {
        end -= 1;
    }
    (start, end)
}

fn is_space(unit: u8) -> bool {
    matches!(unit, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// The table row a name names by any of the names larp's table knows: the row's own name, larp's
/// key of it in its file, an earlier renamed key of `settings.ini`, and any case for a variable
/// and in `controls.ini`.
fn row_named(name: &str) -> Option<&'static Allowed> {
    if let Some(allowed) = ALLOWED.iter().find(|allowed| match allowed.place {
        // larp is a Windows program on every system: it finds a variable in any letter case.
        Place::Variable => allowed.name.eq_ignore_ascii_case(name),
        Place::Argument | Place::File => allowed.name == name,
    }) {
        return Some(allowed);
    }
    ALLOWED.iter().find(|allowed| {
        let Some(f10) = &allowed.f10 else {
            return false;
        };
        match f10.saved {
            Destination::Picture | Destination::Untested | Destination::Layer => {
                let key = renamed_key(name).unwrap_or(name);
                f10.key == key
            }
            Destination::MenuStyle => f10.key == name,
            Destination::Controls => f10.matches_key(name),
        }
    })
}

/// The section of larp's files and the key a stored custom name carries.
pub(crate) fn split_custom(name: &str) -> Option<(Destination, &str)> {
    let (token, key) = name.split_once('/')?;
    Some((Destination::from_token(token)?, key))
}

/// Whether `text` holds a control character, a line separator or one that reorders or hides the
/// text around it, the same set the list's own fields refuse.
fn hidden(text: &str) -> bool {
    text.chars().any(|character| {
        character.is_control()
            || matches!(
                character,
                '\u{061c}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}'
                    | '\u{feff}'
            )
    })
}

/// The longest custom key, and typed variable name, the switch accepts.
const NAME_LIMIT: usize = 256;
/// The longest custom value, and typed variable value, the switch accepts.
const VALUE_LIMIT: usize = 4096;

fn name_has_control(name: &OsStr) -> bool {
    match name.to_str() {
        Some(text) => text.chars().any(char::is_control),
        None => name.as_encoded_bytes().iter().any(u8::is_ascii_control),
    }
}

fn name_len(name: &OsStr) -> usize {
    match name.to_str() {
        Some(text) => text.chars().count(),
        None => name.as_encoded_bytes().len(),
    }
}
