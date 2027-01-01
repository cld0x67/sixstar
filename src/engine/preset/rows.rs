//! The Graphics page's rows: larp's F10 options in larp's order, with what applies to a computer.

use std::collections::BTreeMap;

use super::{Computer, Launch, PresetRef, fits};
use crate::engine::list::{ALLOWED, Allowed, Control, F10, Overrides, Rules, Setting, Source};

/// The Graphics page: one row for each of larp's F10 options in larp's group order, and what larp
/// is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Graphics {
    pub rows: Vec<Row>,
    pub launch: Launch,
    /// The chosen build's name and the rows it does not take or swaps, which gray and tip its
    /// rows; `None` for larp's official release.
    pub build: Option<(String, Rules)>,
}

/// One option on the Graphics page and what applies to it for a computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The name a preset, a change or a fix uses for the option.
    pub name: &'static str,
    pub option: &'static F10,
    pub control: Control,
    /// The control's stops: larp's F10 choices, any value in effect this launcher's table accepts
    /// outside them, and `default` when larp's default is not one of them.
    pub choices: Vec<String>,
    /// The value in effect: the person's change, else the preset's, else SixStar's own default
    /// for the option, else larp's default.
    pub value: RowValue,
    /// Whether the Proton page's switches decide this option.
    pub switch_decided: bool,
}

/// A preset's value for one option and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetValue {
    pub value: String,
    pub source: PresetSource,
}

/// Where a preset's value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetSource {
    /// The signed list says larp recommends it.
    Larp,
    /// The signed list says we measured it.
    Measured,
    /// The person saved it in a preset of their own.
    Own,
}

/// The value in effect of one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowValue {
    /// The preset's choice for this computer.
    Preset(PresetValue),
    /// The person's change; the preset's value stays beside it when the preset set one.
    Person {
        value: String,
        preset: Option<PresetValue>,
    },
    /// Neither the person nor the preset sets it: SixStar's own default for the option, which the
    /// start gives larp unless a change or the preset overrides it.
    Own { value: String },
    /// Neither sets one and SixStar has no own default: larp's default.
    Default,
}

/// The Graphics page's rows for the preset that counts, a computer, the person's changes and the
/// values SixStar gives larp itself ([`crate::engine::launch::graphics::own_defaults`]): all 157
/// options in larp's F10 group order. A change the table cannot use comes back in the launch's
/// `unusable` list and leaves a preset's value in its row; an own preset's setting the table
/// cannot use comes back there too and leaves the row as if the preset set none. The lists
/// `overrides` hold answer what the table can use, as they do for the start.
pub fn graphics(
    overrides: Overrides,
    preset: Option<PresetRef<'_>>,
    computer: &Computer,
    changes: &BTreeMap<String, String>,
    own: &[(&'static str, &'static str)],
) -> Graphics {
    let launch = match preset {
        Some(preset) => preset.launch(overrides, computer, changes),
        None => Launch::new(overrides, None, computer, changes),
    };
    let mut rows = Vec::new();
    for allowed in ALLOWED {
        if let Some(option) = &allowed.f10 {
            let from_preset =
                preset.and_then(|preset| value_of(overrides, preset, allowed.name, computer));
            let change = changes
                .get(allowed.name)
                .filter(|value| overrides.setting(allowed.name, value, None).is_ok())
                .cloned();
            rows.push(row(allowed, option, from_preset, change, own));
        }
    }
    Graphics {
        rows,
        launch,
        build: None,
    }
}

fn row(
    allowed: &'static Allowed,
    option: &'static F10,
    from_preset: Option<PresetValue>,
    change: Option<String>,
    own: &[(&'static str, &'static str)],
) -> Row {
    let name = allowed.name;
    let from_own = own.iter().find_map(|&(own_name, value)| {
        (own_name == name && Setting::new(name, value).is_ok()).then(|| value.to_owned())
    });
    let value = if let Some(value) = change {
        RowValue::Person {
            value,
            preset: from_preset,
        }
    } else if let Some(preset) = from_preset {
        RowValue::Preset(preset)
    } else if let Some(value) = from_own {
        RowValue::Own { value }
    } else {
        RowValue::Default
    };
    let current = match &value {
        RowValue::Preset(preset) => Some(preset.value.as_str()),
        RowValue::Person { value, .. } | RowValue::Own { value } => Some(value.as_str()),
        RowValue::Default => None,
    };
    let control = option.control();
    let mut choices: Vec<String> = option.choices.iter().copied().map(str::to_owned).collect();
    if let Some(current) = current
        && !choices.iter().any(|choice| choice == current)
    {
        choices.push(current.to_owned());
        if control == Control::Slider && current != "default" {
            choices.sort_by(|a, b| numeric(a).total_cmp(&numeric(b)));
        }
    }
    if option.default_choice() && !choices.iter().any(|choice| choice == "default") {
        choices.push("default".to_owned());
    }
    Row {
        name,
        option,
        control,
        choices,
        value,
        switch_decided: allowed.switch_decided(),
    }
}

/// The preset's value for one option, when the lists take it.
fn value_of(
    overrides: Overrides,
    preset: PresetRef<'_>,
    name: &str,
    computer: &Computer,
) -> Option<PresetValue> {
    match preset {
        PresetRef::Listed(preset) => preset
            .settings
            .iter()
            .find(|choice| choice.setting.name() == name && fits(&choice.when, computer))
            .map(|choice| PresetValue {
                value: choice.setting.value().to_owned(),
                source: match choice.source {
                    Source::Larp => PresetSource::Larp,
                    Source::Measured => PresetSource::Measured,
                },
            }),
        PresetRef::Own(preset) => preset
            .settings
            .get(name)
            .filter(|value| overrides.setting(name, value, None).is_ok())
            .map(|value| PresetValue {
                value: value.clone(),
                source: PresetSource::Own,
            }),
    }
}

fn numeric(value: &str) -> f64 {
    let value = value.trim_end_matches('%');
    let value = value.strip_prefix('+').unwrap_or(value);
    value.parse().unwrap_or(f64::NAN)
}
