//! What a report tells of SixStar's settings and of larp's: the values the settings table knows and
//! the person's switches, by name. A path, an address or a typed text is counted, never shown.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use super::credentials;
use crate::engine::list::{ALLOWED, Destination, F10, Setting};
use crate::engine::state::{NamedKind, Profile, Proton, Settings};

/// Stands for a value the table does not know.
const ANOTHER: &str = "(another value)";
/// Stands for what the person made or named.
const OWN: &str = "own";

/// SixStar's settings as a report shows them, under the names the settings file has.
#[derive(Debug, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch of the settings stands here as it is"
)]
struct Shown<'a> {
    sandbox_off: bool,
    lists_off: bool,
    sound: bool,
    controllers: bool,
    network: bool,
    microphone: bool,
    own_data_folder: bool,
    extra_folders: usize,
    writable_extra_folders: usize,
    build: &'a str,
    own_sources: usize,
    profile: &'a str,
    own_presets: usize,
    profile_switches: BTreeMap<&'a str, &'a str>,
    other_profile_switches: usize,
    proton: &'a str,
    hdr: bool,
    ntsync: bool,
    wayland_driver_options: BTreeMap<&'a str, &'a str>,
    other_wayland_driver_options: usize,
    extra_variables: BTreeMap<&'a str, &'a str>,
    other_extra_variables: usize,
    automatic_backups: bool,
    daily_update_check: bool,
    interface_size: u16,
    start_maximized: bool,
}

/// SixStar's settings as a report's text and its ZIP hold them.
pub(super) fn launcher(settings: &Settings) -> String {
    let (profile_switches, other_profile_switches) = known(&settings.profile_switches);
    let (wayland_driver_options, other_wayland_driver_options) =
        known(&settings.wayland_driver_options);
    let (extra_variables, other_extra_variables) = known(&settings.extra_variables);
    let shown = Shown {
        sandbox_off: settings.sandbox_off,
        lists_off: settings.lists_off,
        sound: settings.sound,
        controllers: settings.controllers,
        network: settings.network,
        microphone: settings.microphone,
        own_data_folder: settings.data_folder.is_some(),
        extra_folders: settings.extra_folders.len(),
        writable_extra_folders: settings
            .extra_folders
            .iter()
            .filter(|folder| folder.writable)
            .count(),
        build: match &settings.build {
            Some(id) => id_of_the_list(id),
            None if settings.sources.larp_repository().is_some() => OWN,
            None => "official",
        },
        own_sources: settings.sources.every_address().count(),
        profile: match &settings.profile {
            Profile::Automatic { .. } => "automatic",
            Profile::Named {
                name,
                kind: NamedKind::Listed,
                ..
            } => id_of_the_list(name),
            Profile::Named {
                kind: NamedKind::Own,
                ..
            } => OWN,
            Profile::Unknown { .. } => ANOTHER,
        },
        own_presets: settings.own_presets.len(),
        profile_switches,
        other_profile_switches,
        proton: match &settings.proton {
            Proton::Tested { .. } => "tested",
            Proton::Installed { path, .. } => release_of(path),
            Proton::Unknown { .. } => ANOTHER,
        },
        hdr: settings.hdr,
        ntsync: settings.ntsync,
        wayland_driver_options,
        other_wayland_driver_options,
        extra_variables,
        other_extra_variables,
        automatic_backups: settings.automatic_backups,
        daily_update_check: settings.daily_update_check,
        interface_size: settings.interface_size,
        start_maximized: settings.start_maximized,
    };
    serde_json::to_string_pretty(&shown).expect("plain names, texts and numbers are JSON") + "\n"
}

/// The entries whose name the settings table knows, each with its value where the table takes it,
/// and how many others there are.
fn known(entries: &BTreeMap<String, String>) -> (BTreeMap<&str, &str>, usize) {
    let shown: BTreeMap<&str, &str> = entries
        .iter()
        .filter_map(|(name, value)| {
            let row = ALLOWED.iter().find(|row| row.name == name)?;
            let takes = Setting::new(name, value).is_ok() && !credentials::is_secret(value);
            Some((row.name, if takes { value.as_str() } else { ANOTHER }))
        })
        .collect();
    let others = entries.len() - shown.len();
    (shown, others)
}

/// An id as the signed list writes them, or that it is none.
fn id_of_the_list(id: &str) -> &str {
    let is_id = !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if is_id && !credentials::is_secret(id) {
        id
    } else {
        ANOTHER
    }
}

/// The release an installed Proton's folder is named after, or that it has another name.
fn release_of(folder: &Path) -> &str {
    folder
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| {
            name.strip_prefix("GE-Proton").is_some_and(|numbers| {
                numbers.len() <= 12 && numbers.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            })
        })
        .unwrap_or("another installed one")
}

/// The lines of larp's settings file `name` whose key the settings table knows, or `None` for a
/// file that is none of larp's three.
pub(super) fn larp(name: &str, contents: &str) -> Option<String> {
    let is_here: fn(Destination) -> bool = match name {
        "settings.ini" => Destination::in_settings,
        "menu_style.ini" => |saved| saved == Destination::MenuStyle,
        "controls.ini" => |saved| saved == Destination::Controls,
        _ => return None,
    };
    let mut out = String::new();
    let mut others = 0;
    // Every key and value the table knows is ASCII: without its zeros a UTF-16 file reads the same.
    for line in contents.replace('\0', "").lines() {
        let line = line.trim_start_matches(['\u{feff}', char::REPLACEMENT_CHARACTER]);
        let line = line.split([';', '#']).next().unwrap_or_default().trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        let row = line.split_once('=').and_then(|(key, value)| {
            let key = key.trim();
            let option = ALLOWED.iter().find_map(|row| {
                row.f10
                    .as_ref()
                    .filter(|option| is_here(option.saved) && is_named(option, key))
            })?;
            Some((option, value.trim().trim_matches('"')))
        });
        let Some((option, value)) = row else {
            others += 1;
            continue;
        };
        out.push_str(option.key);
        out.push_str(" = ");
        match (option.read(value), value.parse::<f64>()) {
            (Some(value), _) => out.push_str(value),
            (None, Ok(number)) => out.push_str(&number.to_string()),
            (None, Err(_)) => out.push_str(ANOTHER),
        }
        out.push('\n');
    }
    match others {
        0 => {}
        1 => out.push_str("(1 other line left out)\n"),
        lines => {
            out.push('(');
            out.push_str(&lines.to_string());
            out.push_str(" other lines left out)\n");
        }
    }
    Some(out)
}

/// Whether `key` names `option` in its file: exactly in `settings.ini`, with larp's older keys, and
/// in `menu_style.ini`, in any case in `controls.ini`.
fn is_named(option: &F10, key: &str) -> bool {
    match option.saved {
        Destination::Picture | Destination::Untested | Destination::Layer => {
            F10::renamed_key(key).unwrap_or(key) == option.key
        }
        Destination::MenuStyle => key == option.key,
        Destination::Controls => option.matches_key(key),
    }
}
