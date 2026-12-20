//! The Graphics page's rows: larp's F10 options in larp's order, with what applies to a computer.

use std::collections::BTreeMap;

use super::{Computer, Launch, Preset, fits};
use crate::engine::list::{ALLOWED, Allowed, Control, F10, Setting, Source};

/// The Graphics page: one row for each of larp's F10 options in larp's group order, and what larp
/// is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Graphics {
    pub rows: Vec<Row>,
    pub launch: Launch,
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
    /// The value in effect: the person's change, else the preset's, else larp's default.
    pub value: RowValue,
    /// Whether the Proton page's switches decide this option.
    pub switch_decided: bool,
}

/// A preset's value for one option and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetValue {
    pub value: String,
    pub source: Source,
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
    /// Neither sets one: larp's default.
    Default,
}

/// The Graphics page's rows for the preset that counts, a computer and the person's changes: all
/// 145 options in larp's F10 group order. A change the table cannot use comes back in the
/// launch's `unusable` list and leaves a preset's value in its row.
pub fn graphics(
    preset: Option<&Preset>,
    computer: &Computer,
    changes: &BTreeMap<String, String>,
) -> Graphics {
    let launch = Launch::new(preset, computer, changes);
    let mut rows = Vec::new();
    for allowed in ALLOWED {
        if let Some(option) = &allowed.f10 {
            rows.push(row(allowed, option, preset, computer, changes));
        }
    }
    Graphics { rows, launch }
}

fn row(
    allowed: &'static Allowed,
    option: &'static F10,
    preset: Option<&Preset>,
    computer: &Computer,
    changes: &BTreeMap<String, String>,
) -> Row {
    let name = allowed.name;
    let from_preset = preset.and_then(|preset| {
        preset
            .settings
            .iter()
            .find(|choice| choice.setting.name() == name && fits(&choice.when, computer))
            .map(|choice| PresetValue {
                value: choice.setting.value().to_owned(),
                source: choice.source,
            })
    });
    let change = changes
        .get(name)
        .filter(|value| Setting::new(name, value.as_str()).is_ok())
        .cloned();
    let value = if let Some(value) = change {
        RowValue::Person {
            value,
            preset: from_preset,
        }
    } else if let Some(preset) = from_preset {
        RowValue::Preset(preset)
    } else {
        RowValue::Default
    };
    let current = match &value {
        RowValue::Preset(preset) => Some(preset.value.as_str()),
        RowValue::Person { value, .. } => Some(value.as_str()),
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

fn numeric(value: &str) -> f64 {
    let value = value.trim_end_matches('%');
    let value = value.strip_prefix('+').unwrap_or(value);
    value.parse().unwrap_or(f64::NAN)
}
