//! What a mod may hold and how its names compare, the same on every system. Nothing here touches a
//! file.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::{Error, Installed, Sha256};
use crate::engine::fetch::unpack::{device_name, folded};

pub(super) type Contents = BTreeMap<String, (u64, Sha256)>;
const FILE: u64 = 128 << 20;
const TOTAL: u64 = 512 << 20;
const DEPTH: usize = 16;
pub(super) const ENTRIES: usize = 4096;

#[derive(Default)]
pub(in crate::engine) struct Budget {
    bytes: u64,
    pub(super) entries: usize,
}

impl Budget {
    pub(in crate::engine) fn entry(&mut self, size: u64) -> Result<(), Error> {
        if self.entries == ENTRIES || size > FILE || size > TOTAL - self.bytes {
            return Err(Error::Limit);
        }
        self.entries += 1;
        self.bytes += size;
        Ok(())
    }
}

pub(super) fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}'
            | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e0fff}')
}

pub(in crate::engine) fn component(name: &str) -> Result<(), Error> {
    let normalized = folded(name);
    let stem = normalized.split('.').next().unwrap_or_default().trim_end();
    if name.is_empty()
        || name.len() > 255
        || normalized.ends_with(['.', ' '])
        || normalized.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(hidden)
        || device_name(stem)
    {
        return Err(Error::Path);
    }
    Ok(())
}

pub(in crate::engine) fn path(name: &str) -> Result<(), Error> {
    if name.len() > 255 || name.split('/').count() > DEPTH {
        return Err(Error::Limit);
    }
    name.split('/').try_for_each(component)
}

/// A different spelling of a shared directory is ambiguous on the loader's filesystem.
#[derive(Default)]
pub(in crate::engine) struct Names<'a> {
    files: HashMap<String, &'a Installed>,
    folders: HashMap<String, (&'a str, Vec<&'a Installed>)>,
}

impl<'a> Names<'a> {
    pub(super) fn insert(&mut self, path: &'a str, owner: &'a Installed) {
        for (at, _) in path.match_indices('/') {
            let folder = &path[..at];
            let (_, owners) = self
                .folders
                .entry(folded(folder))
                .or_insert_with(|| (folder, Vec::new()));
            if owners.last().is_none_or(|last| last.slot != owner.slot) {
                owners.push(owner);
            }
        }
        self.files.insert(folded(path), owner);
    }

    pub(super) fn owners(&self, path: &str) -> Vec<&'a Installed> {
        for (at, _) in path.match_indices('/') {
            let folder = &path[..at];
            let key = folded(folder);
            if let Some(owner) = self.files.get(&key) {
                return vec![owner];
            }
            if let Some((original, owners)) = self.folders.get(&key)
                && *original != folder
            {
                return owners.clone();
            }
        }
        let key = folded(path);
        if let Some(owner) = self.files.get(&key) {
            return vec![owner];
        }
        self.folders
            .get(&key)
            .map_or_else(Vec::new, |(_, owners)| owners.clone())
    }
}

pub(super) fn validate(contents: &Contents) -> Result<(), Error> {
    let mut budget = Budget::default();
    let mut library = false;
    let mut seen = HashMap::new();
    for (name, (size, _)) in contents {
        budget.entry(*size)?;
        path(name)?;
        for (at, _) in name.match_indices('/') {
            let folder = &name[..at];
            if let Some(other) = seen.insert(folded(folder), Some(folder))
                && other != Some(folder)
            {
                return Err(Error::Path);
            }
        }
        if seen.insert(folded(name), None).is_some() {
            return Err(Error::Path);
        }
        library |= *size != 0
            && !name.contains('/')
            && Path::new(name).extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("dll") || ext.eq_ignore_ascii_case("asi")
            });
    }
    if !library {
        return Err(Error::NoLibrary);
    }
    Ok(())
}

/// Carries the refused link through an `io::Error` to the sentence that names it.
#[derive(Debug, thiserror::Error)]
#[error("{} is a link", .0.display())]
pub(super) struct LinkAt(pub(super) PathBuf);

/// Every folder on the way to these files, a folder before what lies in it.
pub(super) fn folders<'a>(names: impl Iterator<Item = &'a str>) -> BTreeSet<&'a str> {
    names
        .flat_map(|name| name.match_indices('/').map(move |(at, _)| &name[..at]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No ordinary folder of Windows can hold these, so a picked one cannot show them there.
    #[test]
    fn a_device_and_two_spellings_of_one_name_are_refused() {
        let of = |names: &[&str]| -> Contents {
            let sum = (1, Sha256::from([0; 32]));
            names.iter().map(|name| ((*name).to_owned(), sum)).collect()
        };
        validate(&of(&["one.asi", "prefs/a.ini", "prefs/b.ini"])).unwrap();
        for names in [
            &["CON.dll"][..],
            &["one.asi", "prefs/nul.ini"],
            &["one.asi", "ONE.asi"],
            &["one.asi", "prefs/a.ini", "Prefs/b.ini"],
            &["one.asi", "prefs", "PREFS/a.ini"],
        ] {
            let refused = validate(&of(names));
            assert!(
                matches!(refused, Err(Error::Path)),
                "{names:?}: {refused:?}"
            );
        }
    }
}
