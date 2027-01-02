//! larp's settings export file: the launcher's effective settings as one shareable INI.
//!
//! The file names every offered option by larp's own key in its file, under the sections larp's
//! export uses: `[larp-settings]` with the format and version, then `[settings]` for the options
//! of `settings.ini`, `[menu]` for `menu_style.ini` and `[controls]` for `controls.ini`. Memory
//! budgets and the name the Proton page's switches own are left out of it.
//!
//! The module is pure: [`render`] turns effective settings into text, [`parse`] turns bytes into
//! the settings the table takes, the count of keys skipped and which skipped names the Proton
//! page's switches own, and [`Import::apply`] puts them into the person's single changes. Nothing
//! here opens a file or touches the settings file.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::setting::{
    ALLOWED, Allowed, DefaultValue, Destination, F10, Overrides, Setting, switch_owned,
};

/// larp's name of the file its Export settings row writes beside `settings.ini`.
pub const FILE_NAME: &str = "larp-settings-export.ini";

/// The largest file [`parse`] reads: a settings export is far smaller.
pub const MAX_BYTES: usize = 1 << 20;

const FORMAT: &str = "larp-settings";
const VERSION: u32 = 1;

const HEADER: &str = "larp-settings";
const SETTINGS_SECTION: &str = "settings";
const MENU_SECTION: &str = "menu";
const CONTROLS_SECTION: &str = "controls";

/// The options larp's export leaves out: memory budgets depend on the person's card and memory.
const EXCLUDED: [&str; 2] = ["stream_budget", "card_budget"];

/// Whether `key` names an option the export leaves out, a memory budget.
pub(crate) fn excluded(key: &str) -> bool {
    EXCLUDED.contains(&key)
}

/// The settings the table takes from an import, how many keys were skipped, and which skipped
/// names the Proton page's switches own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// The imported settings, in the order the table holds them.
    pub settings: Vec<Setting>,
    /// Keys skipped: unknown, excluded, owned by the Proton page's switches, in the wrong
    /// section, with a value the table does not take, or a header key with a wrong format or
    /// version. A repeated key is judged by its last line and counted once.
    pub skipped: usize,
    /// The skipped names the Proton page's switches own, in the table's spelling.
    pub switch_decided: BTreeSet<&'static str>,
}

impl Import {
    /// Puts the imported settings into the person's single changes over the present preset, as if
    /// set on the Graphics page: every key the import carries replaces that change, and nothing
    /// else moves.
    pub fn apply(&self, changes: &mut BTreeMap<String, String>) {
        for setting in &self.settings {
            changes.insert(setting.name().to_owned(), setting.value().to_owned());
        }
    }
}

/// Why bytes are not larp's export format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    /// The bytes are over [`MAX_BYTES`].
    #[error("the file is larger than {MAX_BYTES} bytes")]
    TooLarge,
    /// The bytes are neither UTF-8 nor UTF-16 with a byte order mark.
    #[error("the file is not UTF-8 or UTF-16 text")]
    NotText,
}

/// Writes larp's export format for the effective settings: every offered option whose value
/// larp's own file can hold, by larp's key and in the spelling larp writes for that file
/// ([`F10::write`]). An option `effective` does not name stands at larp's own default: `default`
/// in `settings.ini`, and in the other two files the option's default choice where larp has one
/// (`style = classic`, `enabled = 1`, `sensitivity = 1.00`, `see = 20`). A value outside larp's
/// choices and a `default` of an option whose default larp takes from the machine are left out, as
/// larp's file has no text for them. Memory budgets and the name the Proton page's switches own
/// are left out. A name repeated in `effective` counts by its last setting.
pub fn render(effective: &[Setting]) -> String {
    let mut out = format!("[{HEADER}]\nformat = {FORMAT}\nversion = {VERSION}\n");
    for section in [SETTINGS_SECTION, MENU_SECTION, CONTROLS_SECTION] {
        let mut any = false;
        for allowed in ALLOWED {
            let Some(option) = offered(allowed) else {
                continue;
            };
            if section_of(option.saved) != section {
                continue;
            }
            let raw = effective
                .iter()
                .rev()
                .find(|setting| setting.name() == allowed.name)
                .map_or("default", Setting::value);
            let value = match (raw, option.default, option.saved) {
                (
                    "default",
                    DefaultValue::Choice(choice),
                    Destination::MenuStyle | Destination::Controls,
                ) => choice,
                ("default", DefaultValue::FollowsProfile, Destination::Controls) => {
                    // larp's `keyboard_driving` is on with the profile `classic` and off otherwise.
                    let profile = effective
                        .iter()
                        .rev()
                        .find(|setting| setting.name() == "profile")
                        .map_or("classic", Setting::value);
                    if profile == "classic" { "on" } else { "off" }
                }
                _ => raw,
            };
            let Some(written) = option.write(value) else {
                continue;
            };
            if !any {
                writeln!(out, "\n[{section}]").expect("writing to a string");
                any = true;
            }
            let key = option.key;
            writeln!(out, "{key} = {written}").expect("writing to a string");
        }
    }
    out
}

/// Reads bytes as larp's export format: every key naming an offered option of the table in its
/// section with a value larp's import takes ([`F10::read_export`]) becomes a setting; every other
/// key is skipped and counted, never an error. A comment behind a value and
/// a quoted value are read as larp's settings file reader reads them.
///
/// # Errors
///
/// [`ImportError::TooLarge`] when the bytes are over [`MAX_BYTES`], and [`ImportError::NotText`]
/// when they are not UTF-8 or UTF-16 with a byte order mark.
pub fn parse(bytes: &[u8]) -> Result<Import, ImportError> {
    parse_with(bytes, Overrides::strict())
}

/// [`parse`] as the lists `overrides` hold let it be. With the lists off, a key the table lacks in
/// a `[settings]`, `[menu]` or `[controls]` section is kept as a custom setting for that section
/// of larp's files (`picture`, `menu` or `controls`), and a key the table knows keeps the table's
/// place and takes any value without a hidden character. With the lists on, everything is as
/// [`parse`] reads it.
///
/// # Errors
///
/// As [`parse`].
pub fn parse_with(bytes: &[u8], overrides: Overrides) -> Result<Import, ImportError> {
    if bytes.len() > MAX_BYTES {
        return Err(ImportError::TooLarge);
    }
    let text = decode(bytes)?;
    let text = text.trim_start_matches('\u{feff}');
    let mut lines: BTreeMap<(String, String), Taken> = BTreeMap::new();
    let mut skipped = 0usize;
    let mut section = String::new();
    for raw in text.lines() {
        let trimmed = raw.trim_start();
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            let line = raw.split([';', '#']).next().unwrap_or("").trim();
            if let Some(name) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                section = name.trim().to_ascii_lowercase();
                continue;
            }
        }
        let Some((key, value)) = raw.split_once('=') else {
            skipped += 1;
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let taken = take(&section, &key, value_before_comment(value), overrides);
        lines.insert((section.clone(), key), taken);
    }
    let mut settings = Vec::new();
    let mut switch_decided = BTreeSet::new();
    for taken in lines.into_values() {
        match taken {
            Taken::Header => {}
            Taken::Setting(setting) => settings.push(setting),
            Taken::SwitchOwned(name) => {
                switch_decided.insert(name);
                skipped += 1;
            }
            Taken::Skipped => skipped += 1,
        }
    }
    settings.sort_by_key(table_place);
    Ok(Import {
        settings,
        skipped,
        switch_decided,
    })
}

/// The value of a `key = value` line, without its inline comment: a `;` or `#` anywhere starts a
/// comment outside double quotes; inside quotes a value may hold either, up to the closing quote
/// followed by spaces and a comment or only spaces.
fn value_before_comment(value: &str) -> &str {
    let start = value.len() - value.trim_start().len();
    if let Some(rest) = value[start..].strip_prefix('"') {
        let quotes: Vec<usize> = rest.match_indices('"').map(|(at, _)| at).collect();
        let end = quotes
            .iter()
            .copied()
            .find(|&at| {
                let after = rest[at + 1..].trim_start();
                after.starts_with(';') || after.starts_with('#')
            })
            .or_else(|| {
                quotes
                    .last()
                    .copied()
                    .filter(|&at| rest[at + 1..].trim().is_empty())
            });
        if let Some(end) = end {
            return &rest[..end];
        }
    }
    let comment = value.find([';', '#']);
    value[..comment.unwrap_or(value.len())].trim()
}

/// What one line of the file becomes, once repeated lines are folded to the last one.
enum Taken {
    /// A right `format` or `version` line of `[larp-settings]`.
    Header,
    Setting(Setting),
    /// A name the Proton page's switches own, skipped for that reason.
    SwitchOwned(&'static str),
    Skipped,
}

fn take(section: &str, key: &str, value: &str, overrides: Overrides) -> Taken {
    if let Some(name) = switch_owned(key) {
        return Taken::SwitchOwned(name);
    }
    if section == HEADER {
        let right = match key {
            "format" => value.eq_ignore_ascii_case(FORMAT),
            "version" => value.parse::<u32>().ok() == Some(VERSION),
            _ => false,
        };
        return if right { Taken::Header } else { Taken::Skipped };
    }
    if let Some((allowed, option)) = row(section, key) {
        if allowed.switch_decided() {
            return Taken::SwitchOwned(allowed.name);
        }
        if let Some(value) = option.read_export(value)
            && let Ok(setting) = overrides.setting(allowed.name, value, None)
        {
            return Taken::Setting(setting);
        }
        if overrides.lists_off() {
            return match overrides.setting(allowed.name, value, None) {
                Ok(setting) => Taken::Setting(setting),
                Err(_) => Taken::Skipped,
            };
        }
        return Taken::Skipped;
    }
    if !overrides.lists_off() {
        return Taken::Skipped;
    }
    // A key the table knows keeps the table's place, whatever section the file put it under.
    let renamed = if section == SETTINGS_SECTION {
        F10::renamed_key(key).unwrap_or(key)
    } else {
        key
    };
    if let Some((allowed, option)) = ALLOWED.iter().find_map(|allowed| {
        let option = allowed.f10?;
        (option.key == renamed).then_some((allowed, option))
    }) {
        if allowed.switch_decided() {
            return Taken::SwitchOwned(allowed.name);
        }
        // Memory budgets are left out of an export on purpose.
        if EXCLUDED.contains(&option.key) {
            return Taken::Skipped;
        }
        let value = option
            .read_export(value)
            .map_or_else(|| value.to_owned(), str::to_owned);
        return match overrides.setting(allowed.name, &value, None) {
            Ok(setting) => Taken::Setting(setting),
            Err(_) => Taken::Skipped,
        };
    }
    let destination = match section {
        SETTINGS_SECTION => Destination::Picture,
        MENU_SECTION => Destination::MenuStyle,
        CONTROLS_SECTION => Destination::Controls,
        _ => return Taken::Skipped,
    };
    match overrides.setting(key, value, Some(destination)) {
        Ok(setting) => Taken::Setting(setting),
        Err(_) => Taken::Skipped,
    }
}

/// The table row and its F10 option for a line of an export: an option saved in that section's
/// file, not a memory budget; a name the Proton page's switches own comes back too so [`take`]
/// can say why it was skipped. A `[settings]` line under one of larp's renamed old keys names its
/// current key, as larp's import reads it.
fn row(section: &str, key: &str) -> Option<(&'static Allowed, F10)> {
    let key = if section == SETTINGS_SECTION {
        F10::renamed_key(key).unwrap_or(key)
    } else {
        key
    };
    ALLOWED.iter().find_map(|allowed| {
        let option = allowed.f10?;
        (!EXCLUDED.contains(&option.key)
            && option.key == key
            && section_of(option.saved) == section)
            .then_some((allowed, option))
    })
}

/// The offered F10 option of a table row the launcher may write or apply.
fn offered(allowed: &Allowed) -> Option<F10> {
    let option = allowed.f10?;
    (!EXCLUDED.contains(&option.key) && !allowed.switch_decided()).then_some(option)
}

/// The export section of a destination.
fn section_of(destination: Destination) -> &'static str {
    match destination {
        Destination::Picture | Destination::Untested | Destination::Layer => SETTINGS_SECTION,
        Destination::MenuStyle => MENU_SECTION,
        Destination::Controls => CONTROLS_SECTION,
    }
}

/// The row's place in the table, to return imported settings in the table's order.
fn table_place(setting: &Setting) -> usize {
    setting
        .allowed()
        .and_then(|allowed| ALLOWED.iter().position(|row| std::ptr::eq(row, allowed)))
        .unwrap_or(usize::MAX)
}

fn decode(bytes: &[u8]) -> Result<String, ImportError> {
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        return utf16(rest, u16::from_be_bytes);
    }
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| ImportError::NotText)
}

fn utf16(rest: &[u8], word: fn([u8; 2]) -> u16) -> Result<String, ImportError> {
    let (pairs, tail) = rest.as_chunks::<2>();
    if !tail.is_empty() {
        return Err(ImportError::NotText);
    }
    char::decode_utf16(pairs.iter().map(|pair| word(*pair)))
        .collect::<Result<String, _>>()
        .map_err(|_| ImportError::NotText)
}
