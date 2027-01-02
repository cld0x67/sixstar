//! What a start takes of the entries the person saved, as the lists answer for each: one reading of
//! them for the start on every system, larp's files and the window's advice.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt;

use crate::engine::list::{self, LetThrough, Overrides, Place, Setting, escaped};
use crate::engine::preset;
use crate::engine::state::Settings;

/// A saved entry left out of a start, and why. It stays saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub name: String,
    pub why: String,
}

/// One line, whatever the name holds.
impl fmt::Display for LeftOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", escaped(&self.name), self.why)
    }
}

/// What a start takes of the entries typed on the Proton page.
#[derive(Debug, Default)]
pub(super) struct Typed {
    /// Rows of the table, in the order they count: of two with one name, the later one.
    pub(super) rows: Vec<Setting>,
    /// Variables the table lacks, by name and value.
    pub(super) variables: Vec<(String, String)>,
    pub(super) let_through: LetThrough,
    pub(super) left_out: Vec<LeftOut>,
}

impl Typed {
    /// As a start of another engine takes them: what larp alone reads is left out by name, its
    /// variables, its arguments and the values of its files.
    pub(super) fn without_larps(mut self) -> Self {
        let is_larps = |name: &str| {
            let start = name.get(.."LARP_".len()).unwrap_or_default();
            start.eq_ignore_ascii_case("LARP_")
        };
        let taken = &mut self.let_through.taken;
        let names: BTreeSet<String> = self
            .rows
            .extract_if(.., |row| {
                row.place() != Place::Variable || is_larps(row.name())
            })
            .map(|row| row.name().to_owned())
            .chain(
                self.variables
                    .extract_if(.., |(name, _)| is_larps(name))
                    .map(|(name, _)| name),
            )
            .chain(taken.extract_if(.., |name| is_larps(name)))
            .collect();
        let given = &mut self.let_through.variables;
        given.retain(|name| !names.contains(name));
        self.left_out.extend(names.into_iter().map(|name| LeftOut {
            name,
            // PLACEHOLDER(copy)
            why: "only larp reads it".to_owned(),
        }));
        self
    }
}

/// The entries typed on the Proton page, for a start that gives the variables `own` itself.
pub(super) fn typed(settings: &Settings, own: &BTreeSet<OsString>) -> Typed {
    let overrides = Overrides::of(settings);
    let mut typed = Typed::default();
    for (name, value) in settings.launch_overrides() {
        match overrides.typed(name, value) {
            list::Typed::Row(setting) => {
                if setting.place() != Place::File && Setting::new(name, value).is_err() {
                    let row = setting.name().to_owned();
                    typed.let_through.variables.push(row);
                }
                typed.rows.push(setting);
            }
            list::Typed::Variable if !own.iter().any(|own| own.eq_ignore_ascii_case(name)) => {
                typed.let_through.variables.push(name.clone());
                typed.variables.push((name.clone(), value.clone()));
            }
            list::Typed::Variable | list::Typed::Taken => {
                typed.let_through.taken.push(name.clone());
            }
            list::Typed::Refused(why) => typed.left_out.push(LeftOut {
                name: name.clone(),
                why: why.to_string(),
            }),
        }
    }
    typed
}

/// The table's rows among the typed entries, as a start gives them to larp. A row larp keeps in its
/// files goes there only with the lists off.
pub(crate) fn typed_rows(settings: &Settings) -> impl Iterator<Item = Setting> {
    let overrides = Overrides::of(settings);
    settings
        .launch_overrides()
        .filter_map(move |(name, value)| match overrides.typed(name, value) {
            list::Typed::Row(setting) => Some(setting),
            list::Typed::Variable | list::Typed::Taken | list::Typed::Refused(_) => None,
        })
}

/// `preset`, the preset's settings and the person's single changes, as the lists let a start take
/// them, with the typed entries that go into larp's files over them.
pub(super) fn given(settings: &Settings, preset: &[Setting]) -> Vec<Setting> {
    let overrides = Overrides::of(settings);
    preset
        .iter()
        .filter_map(|setting| overrides.recheck(setting).ok())
        .chain(typed_rows(settings).filter(|setting| setting.place() == Place::File))
        .collect()
}

/// The settings of [`given`] that the table alone would have refused, by stored name.
pub(super) fn beyond_the_table(given: &[Setting]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for setting in given {
        if Overrides::strict().recheck(setting).is_err()
            && !names.iter().any(|name| name == setting.name())
        {
            names.push(setting.name().to_owned());
        }
    }
    names
}

/// The person's single changes and the settings of the own preset they chose that the lists leave
/// out of a start.
pub(super) fn left_out_changes(settings: &Settings) -> Vec<LeftOut> {
    preset::unusable(settings)
        .into_iter()
        .map(|left_out| LeftOut {
            name: left_out.name,
            why: left_out.why.to_string(),
        })
        .collect()
}
