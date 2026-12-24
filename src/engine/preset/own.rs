//! Saving, changing, renaming, deleting and choosing presets of the person's own.
//!
//! Each operation changes the settings in memory and leaves them for the window to save through
//! the settings file's own atomic write. A refusal changes nothing and says what kind it is, for
//! the window to word.

use std::collections::BTreeMap;

use super::{Chosen, Computer, Launch, resolve};
use crate::engine::list::{List, Overrides, Setting};
use crate::engine::state::{NamedKind, OwnPreset, Profile, Settings};

/// The longest own preset name, in characters.
const MAX_NAME: usize = 64;

/// Why an own-preset operation refused. Each refusal is a kind of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PresetError {
    #[error("the preset name is empty")]
    EmptyName,
    #[error("the preset name is longer than 64 characters")]
    LongName,
    #[error("the preset name has a control character")]
    ControlCharacter,
    #[error("a preset of the list has this name")]
    ListName,
    #[error("another own preset has this name")]
    OwnName,
    #[error("there is no own preset with this name")]
    UnknownOwn,
    #[error("the list has no preset with this id")]
    UnknownListed,
}

/// A preset to choose: one of the signed list's or one the person saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetChoice {
    /// A preset of the signed list, by its id.
    Listed(String),
    /// The person's own preset, by its name.
    Own(String),
}

/// Saves the effective settings as a new own preset named `name`, chooses it and clears the
/// person's single changes. The effective settings are the preset's values for `computer`, the
/// own preset's when one is chosen, with the person's changes over them.
///
/// # Errors
///
/// A [`PresetError`] kind when the name is refused; the settings stay as they were.
pub fn save_as(
    settings: &mut Settings,
    list: &List,
    computer: &Computer,
    name: &str,
) -> Result<(), PresetError> {
    let name = checked_name(name, list, &settings.own_presets, None)?;
    let values = effective(settings, list, computer, None);
    settings
        .own_presets
        .push(OwnPreset::new(name.clone(), values));
    settings.profile = Profile::own(name);
    settings.profile_switches.clear();
    Ok(())
}

/// Replaces the settings of the own preset named `name` with the effective settings and clears the
/// person's single changes. The preset keeps its place and the fields a newer launcher wrote
/// inside it.
///
/// # Errors
///
/// [`PresetError::UnknownOwn`] when no own preset has this name; the settings stay as they were.
pub fn update(
    settings: &mut Settings,
    list: &List,
    computer: &Computer,
    name: &str,
) -> Result<(), PresetError> {
    let index = find_own(&settings.own_presets, name)?;
    let values = effective(settings, list, computer, Some(&settings.own_presets[index]));
    settings.own_presets[index].settings = values;
    settings.profile_switches.clear();
    Ok(())
}

/// Renames the own preset `from` to `to`, keeping its place. When it is the chosen preset, the
/// choice follows it.
///
/// # Errors
///
/// [`PresetError::UnknownOwn`] when no own preset is named `from`, or a name refusal; the settings
/// stay as they were.
pub fn rename(
    settings: &mut Settings,
    list: &List,
    from: &str,
    to: &str,
) -> Result<(), PresetError> {
    let index = find_own(&settings.own_presets, from)?;
    let name = checked_name(to, list, &settings.own_presets, Some(index))?;
    settings.own_presets[index].name.clone_from(&name);
    if let Profile::Named {
        name: chosen,
        kind: NamedKind::Own,
        ..
    } = &mut settings.profile
        && chosen.as_str() == from
    {
        *chosen = name;
    }
    Ok(())
}

/// Deletes the own preset named `name`. Deleting the chosen one returns to the automatic pick.
///
/// # Errors
///
/// [`PresetError::UnknownOwn`] when no own preset has this name; the settings stay as they were.
pub fn delete(settings: &mut Settings, name: &str) -> Result<(), PresetError> {
    let index = find_own(&settings.own_presets, name)?;
    settings.own_presets.remove(index);
    let chosen = matches!(
        &settings.profile,
        Profile::Named {
            name: chosen,
            kind: NamedKind::Own,
            ..
        } if chosen == name
    );
    if chosen {
        settings.profile = Profile::automatic();
    }
    Ok(())
}

/// Chooses a preset of the list or one of the person's own. The person's single changes stay.
/// Choosing the preset that is chosen already changes nothing: the stored choice keeps the fields
/// a newer launcher wrote inside it.
///
/// # Errors
///
/// [`PresetError::UnknownListed`] when the list has no preset with that id, or
/// [`PresetError::UnknownOwn`] when no own preset has that name; the settings stay as they were.
pub fn choose(
    settings: &mut Settings,
    list: &List,
    choice: PresetChoice,
) -> Result<(), PresetError> {
    match choice {
        PresetChoice::Listed(id) => {
            if !list.presets.iter().any(|preset| preset.id == id) {
                return Err(PresetError::UnknownListed);
            }
            if settings.profile.listed() == Some(id.as_str()) {
                return Ok(());
            }
            settings.profile = Profile::named(id);
        }
        PresetChoice::Own(name) => {
            find_own(&settings.own_presets, &name)?;
            if settings.profile.own_name() == Some(name.as_str()) {
                return Ok(());
            }
            settings.profile = Profile::own(name);
        }
    }
    Ok(())
}

/// The settings larp is started with from `settings` on `computer`, by setting name, textually
/// carrying on every setting this launcher's table does not take: among the person's single
/// changes, in the chosen own preset, and in `target`, the own preset an update replaces.
fn effective(
    settings: &Settings,
    list: &List,
    computer: &Computer,
    target: Option<&OwnPreset>,
) -> BTreeMap<String, String> {
    let overrides = Overrides::of(settings);
    let chosen = resolve(list, computer, &settings.profile, &settings.own_presets);
    let own = match chosen.as_ref() {
        Some(Chosen::Own(picked)) => Some(picked.preset),
        Some(Chosen::Listed(_)) | None => None,
    };
    let launch = match chosen {
        Some(chosen) => {
            chosen
                .preset()
                .launch_with(overrides, computer, &settings.profile_switches)
        }
        None => Launch::new_with(overrides, None, computer, &settings.profile_switches),
    };
    let mut values: BTreeMap<String, String> = launch
        .settings
        .into_iter()
        .map(|applied| {
            (
                applied.setting.name().to_owned(),
                applied.setting.value().to_owned(),
            )
        })
        .collect();
    // What this launcher's table does not take stays for the launcher that wrote it.
    for left in &launch.unusable {
        if let Some(value) = settings
            .profile_switches
            .get(&left.name)
            .or_else(|| own?.settings.get(&left.name))
        {
            values.insert(left.name.clone(), value.clone());
        }
    }
    if let Some(target) = target {
        for (name, value) in &target.settings {
            // The table does not take it: the launcher that wrote it keeps it untouched.
            if Setting::new(name, value).is_err() {
                values.entry(name.clone()).or_insert_with(|| value.clone());
            }
        }
    }
    values
}

fn find_own(own: &[OwnPreset], name: &str) -> Result<usize, PresetError> {
    own.iter()
        .position(|preset| preset.name == name)
        .ok_or(PresetError::UnknownOwn)
}

/// The trimmed name, when it may be used for an own preset other than the one at `renaming`.
fn checked_name(
    name: &str,
    list: &List,
    own: &[OwnPreset],
    renaming: Option<usize>,
) -> Result<String, PresetError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(PresetError::EmptyName);
    }
    if name.chars().count() > MAX_NAME {
        return Err(PresetError::LongName);
    }
    if name.chars().any(char::is_control) {
        return Err(PresetError::ControlCharacter);
    }
    if list
        .presets
        .iter()
        .any(|preset| same_name(&preset.name, name))
    {
        return Err(PresetError::ListName);
    }
    if own
        .iter()
        .enumerate()
        .any(|(at, preset)| Some(at) != renaming && same_name(&preset.name, name))
    {
        return Err(PresetError::OwnName);
    }
    Ok(name.to_owned())
}

/// Whether two names are the same ignoring case.
fn same_name(one: &str, other: &str) -> bool {
    one.chars()
        .flat_map(char::to_lowercase)
        .eq(other.chars().flat_map(char::to_lowercase))
}
