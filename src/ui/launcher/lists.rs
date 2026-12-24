//! The window's side of the one switch over the lists SixStar refuses by: what the Proton page
//! and the Graphics page make of each entry, and how the entries are saved, shown and removed.

#[cfg(target_os = "linux")]
use crate::engine::list::Place;
use crate::engine::list::{Destination, Fault, Overrides, Setting, Typed, split_custom};
#[cfg(target_os = "linux")]
use crate::engine::state::Settings;
#[cfg(target_os = "linux")]
use crate::ui::screen::VariableRow;
use crate::ui::screen::{GraphicsKind, SettingFile, Spot};
use crate::ui::view::printable;
use crate::ui::words;

use super::Worker;

/// Which box of the variable form a refusal names.
pub(in crate::ui) enum RefusalField {
    Name,
    Value,
}

/// The key a typed variable entry is saved under, or why the Proton page's form refuses it.
///
/// With the lists off this is the strict `Setting::for_launch` answer, as before; with them on a
/// name a table row knows keeps that row's name and place, SixStar's own names are saved to say
/// they aren't used, and any other storable name and value is a variable.
pub(in crate::ui) fn variable_stored_name(
    name: &str,
    value: &str,
    lists_off: bool,
) -> Result<String, (RefusalField, String)> {
    if !lists_off {
        return Setting::for_launch(name, value)
            .map(|_| name.to_owned())
            .map_err(|fault| {
                let sentence = match &fault {
                    Fault::UnknownSetting(_) => words::refused_variable(&printable(name)),
                    _ => words::FAULT.to_owned(),
                };
                let field = match &fault {
                    Fault::UnknownSetting(_) => RefusalField::Name,
                    _ => RefusalField::Value,
                };
                (field, sentence)
            });
    }
    let overrides = Overrides::from_switch(true);
    match overrides.typed(name, value) {
        Typed::Row(setting) if setting.is_default() => {
            let row = setting.allowed().map_or("", |allowed| allowed.name);
            let fault = Fault::Value {
                name: row,
                value: "default".to_owned(),
            };
            Err((RefusalField::Value, words::left_out_fault(&fault)))
        }
        Typed::Row(setting) => Ok(setting.name().to_owned()),
        Typed::Variable | Typed::Taken => Ok(name.to_owned()),
        Typed::Refused(fault) => {
            let field = match &fault {
                Fault::Empty {
                    field: "variable name" | "setting name",
                }
                | Fault::Hidden {
                    field: "variable name" | "setting name",
                }
                | Fault::TooLong {
                    field: "variable name" | "setting name",
                    ..
                }
                | Fault::Word {
                    field: "variable name" | "setting",
                    ..
                } => RefusalField::Name,
                _ => RefusalField::Value,
            };
            Err((field, words::left_out_fault(&fault)))
        }
    }
}

/// What a typed custom setting is under the file the person picked, or why the form refuses it.
///
/// A name the page has is a row: its own table row and place. A name the table lacks becomes a
/// custom line of the picked file once larp's reader gives it back as typed.
pub(in crate::ui) fn setting_entry(
    name: &str,
    value: &str,
    destination: Destination,
    lists_off: bool,
) -> Result<Setting, String> {
    let overrides = Overrides::from_switch(lists_off);
    let setting = overrides
        .setting(name, value, Some(destination))
        .map_err(|fault| words::setting_refused(&fault))?;
    if let Some(allowed) = setting.allowed() {
        if allowed.f10.is_none() || allowed.name == "profile" {
            return Err(words::SETTING_NOT_ON_PAGE.to_owned());
        }
        if setting.switch_decided()
            && (allowed.name != "LARP_HDR" || !matches!(value, "0" | "1" | "on" | "off"))
        {
            let fault = Fault::Value {
                name: allowed.name,
                value: value.to_owned(),
            };
            return Err(words::setting_refused(&fault));
        }
    }
    Ok(setting)
}

/// Whether a new value for the person's own setting `stored` is kept, or why it is refused.
pub(in crate::ui) fn custom_value_entry(
    stored: &str,
    value: &str,
    lists_off: bool,
) -> Result<(), String> {
    if split_custom(stored).is_none() {
        return Err(words::SETTING_NOT_ON_PAGE.to_owned());
    }
    let overrides = Overrides::from_switch(lists_off);
    match overrides.setting(stored, value, None) {
        Ok(setting) if setting.custom().is_some() => Ok(()),
        Ok(_) => Err(words::SETTING_NOT_ON_PAGE.to_owned()),
        Err(fault) => Err(words::setting_refused(&fault)),
    }
}

/// The saved variables of the Proton page as its list shows them, each with what the next start
/// does with it.
#[cfg(target_os = "linux")]
pub(super) fn variable_rows(settings: &Settings) -> Vec<VariableRow> {
    let lists_off = settings.lists_off;
    let overrides = Overrides::from_switch(lists_off);
    settings
        .extra_variables
        .iter()
        .map(|(name, value)| {
            let row = |shown: &str, value: &str, line: String, dimmed: bool| VariableRow {
                name: shown.to_owned(),
                value: value.to_owned(),
                line,
                dimmed,
            };
            if !lists_off {
                return match Setting::for_launch(name, value) {
                    Ok(setting) => row(setting.name(), setting.value(), String::new(), false),
                    Err(fault) => row(
                        name,
                        value,
                        format!("{}{}", words::LEFT_OUT, words::variable_left_out(&fault)),
                        true,
                    ),
                };
            }
            match overrides.typed(name, value) {
                Typed::Row(setting) if setting.is_default() => {
                    let allowed = setting.allowed().map_or("", |allowed| allowed.name);
                    let fault = Fault::Value {
                        name: allowed,
                        value: "default".to_owned(),
                    };
                    row(
                        name,
                        value,
                        format!("{}{}", words::LEFT_OUT, words::left_out_fault(&fault)),
                        true,
                    )
                }
                Typed::Row(setting) => {
                    let line = if setting.place() == Place::File {
                        words::VARIABLE_FILE.to_owned()
                    } else {
                        String::new()
                    };
                    row(setting.name(), setting.value(), line, false)
                }
                Typed::Variable => row(name, value, String::new(), false),
                Typed::Taken => row(name, value, words::VARIABLE_TAKEN.to_owned(), false),
                Typed::Refused(fault) => row(
                    name,
                    value,
                    format!("{}{}", words::LEFT_OUT, words::left_out_fault(&fault)),
                    true,
                ),
            }
        })
        .collect()
}

/// The Graphics page's one-shot ask to bring a row into view, and its count.
#[derive(Default)]
pub(super) struct Window {
    reveal_seq: u64,
    reveal: Option<String>,
}

impl Worker {
    /// Adds a typed variable entry, as the Proton page's form passed it.
    pub(super) fn add_variable(&mut self, name: &str, value: &str) {
        let lists_off = self.more.lists_off;
        let Ok(key) = variable_stored_name(name, value, lists_off) else {
            return;
        };
        self.more.extra_variables.insert(key, value.to_owned());
        self.changed(Spot::Variables);
    }

    /// Removes the saved variable entry at `index` of the page's list.
    pub(super) fn remove_variable(&mut self, index: usize) {
        let name = self.more.extra_variables.keys().nth(index).cloned();
        if let Some(name) = name {
            self.more.extra_variables.remove(&name);
            self.changed(Spot::Variables);
        }
    }

    /// Adds a setting of larp's from the Graphics page's form, or sets the row the name names.
    pub(super) fn add_custom_setting(&mut self, file: SettingFile, name: &str, value: &str) {
        let lists_off = self.more.lists_off;
        let Ok(setting) = setting_entry(name, value, file.destination(), lists_off) else {
            return;
        };
        if let Some(allowed) = setting.allowed() {
            if setting.switch_decided() {
                if allowed.name == "LARP_HDR" {
                    self.more.hdr = matches!(value, "1" | "on");
                    let spot = self.graphics_spot("LARP_HDR").unwrap_or(Spot::Preset);
                    self.changed(spot);
                    self.reveal_graphics("LARP_HDR");
                }
                return;
            }
            let row = allowed.name.to_owned();
            self.pick_graphics(&row, setting.value());
            self.reveal_graphics(&row);
            return;
        }
        let stored = setting.name().to_owned();
        self.more
            .profile_switches
            .insert(stored.clone(), setting.value().to_owned());
        self.more.decided(&stored);
        let spot = self.graphics_spot(&stored).unwrap_or(Spot::Graphics(0));
        self.changed(spot);
        self.reveal_graphics(&stored);
    }

    /// Sets the person's own setting `stored` to `value`, as the row's value box passed it.
    pub(super) fn set_custom_setting(&mut self, stored: &str, value: &str) {
        let lists_off = self.more.lists_off;
        if custom_value_entry(stored, value, lists_off).is_err() {
            return;
        }
        self.more
            .profile_switches
            .insert(stored.to_owned(), value.to_owned());
        self.more.decided(stored);
        let spot = self.graphics_spot(stored).unwrap_or(Spot::Graphics(0));
        self.changed(spot);
    }

    /// Removes the person's own setting `name` from the page and the start: their single change
    /// first, else the entry of the chosen own preset.
    pub(super) fn remove_custom_setting(&mut self, name: &str) {
        let mut removed = self.more.profile_switches.remove(name).is_some();
        if !removed
            && let Some(own) = self.more.profile.own_name().map(str::to_owned)
            && let Some(preset) = self
                .more
                .own_presets
                .iter_mut()
                .find(|preset| preset.name == own)
        {
            removed = preset.settings.remove(name).is_some();
        }
        if !removed {
            return;
        }
        self.more.decided(name);
        let spot = self.graphics_spot(name).unwrap_or(Spot::Preset);
        self.changed(spot);
    }

    /// The row of the Graphics page named `name`, for the message beside it.
    pub(super) fn graphics_spot(&self, name: &str) -> Option<Spot> {
        self.graphics_shown()
            .rows
            .iter()
            .position(|row| {
                matches!(row.kind, GraphicsKind::Option | GraphicsKind::Custom) && row.name == name
            })
            .map(Spot::Graphics)
    }

    /// Asks the Graphics page to bring the row `name` into view.
    pub(super) fn reveal_graphics(&mut self, name: &str) {
        self.lists_window.reveal_seq = self.lists_window.reveal_seq.wrapping_add(1);
        self.lists_window.reveal = Some(name.to_owned());
    }

    /// What the Graphics page should bring into view, and the count of the ask.
    pub(super) fn graphics_reveal(&self) -> (Option<String>, u64) {
        (
            self.lists_window.reveal.clone(),
            self.lists_window.reveal_seq,
        )
    }

    /// The last ask was handed to the window.
    pub(super) fn clear_graphics_reveal(&mut self) {
        self.lists_window.reveal = None;
    }
}
