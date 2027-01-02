//! Own builds: the builds a person added by a repository link.
//!
//! One repository is one own build: its source is the canonical larp source of that repository,
//! whatever archive or program was chosen, so its folder, record, saves, shader cache and played
//! time keep the keys they had when the link lived in Settings > Sources. The chosen file rule
//! and program live in the settings entry and in the installation's record, never in the source.

use std::ffi::OsStr;
use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::release::{self, RawAsset, RawRelease, Unfit, archive_of, ends_with, larp_asset};
use super::{LARP_EXECUTABLE, Mark, Release, Source, THIS_SYSTEM, own_source, repository_larp_id};
use crate::engine::fetch::{Archive, Asset, Download, Split};
use crate::engine::list::{self, Build, CardMaker, List, System};

/// The mark in a stored file rule that stands for the release's tag.
pub(crate) const TAG_MARK: &str = "{tag}";
/// A repository link is no longer than an address the list takes.
const MAX_LINK: usize = 2048;
/// The longest owner or repository name taken; GitHub allows 100.
const MAX_OWNER: usize = 100;
/// The longest file name an archive may have.
const MAX_NAME: usize = 255;
/// The longest file rule taken: a file name with the tag mark written in and literal braces
/// doubled so the rule reads back.
const MAX_RULE: usize = 2 * MAX_NAME + TAG_MARK.len();
/// The parts of an archive's name that say it is for another system than a build runs on here, or
/// that it holds the source, as the list's rule leaves them out.
const OTHER_SYSTEMS: [&str; 5] = ["linux", "macos", "mac", "osx", "darwin"];
const SOURCE: [&str; 3] = ["src", "source", "sources"];

/// Parses a pasted repository link into `https://<host>/<owner>/<name>`: spaces around it go, the
/// scheme and host count in any case, a trailing `/`, a `.git` in any case and every path after
/// the name go, the host is written in lower case and owner and name stay as typed. `None` for a
/// query, a fragment, a user, a port, another scheme or anything else that is no such link.
pub fn repository_link(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_LINK || text.contains(['?', '#']) {
        return None;
    }
    let (scheme, rest) = text.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let (host, path) = rest.split_once('/')?;
    if host.is_empty()
        || host.contains([':', '@'])
        || !list::is_word(host)
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
    {
        return None;
    }
    let host = host.to_ascii_lowercase();
    if list::is_local_host(&host) {
        return None;
    }
    let mut parts = path.split('/');
    let owner = parts.next()?;
    let typed = parts.next()?;
    let name = match typed.strip_suffix(".git") {
        Some(name) => name,
        None => {
            let bytes = typed.as_bytes();
            if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".git") {
                &typed[..typed.len() - 4]
            } else {
                typed
            }
        }
    };
    if !list::is_word(owner)
        || !list::is_word(name)
        || owner.len() > MAX_OWNER
        || name.len() > MAX_OWNER
    {
        return None;
    }
    Some(format!("https://{host}/{owner}/{name}"))
}

/// Whether two repository addresses name the same repository, without regard to case.
pub fn same_repository(one: &str, other: &str) -> bool {
    one.eq_ignore_ascii_case(other)
}

/// The repository an address names as `https://<host>/<owner>/<name>`, with the host in lower
/// case: a release file's address names its repository this way.
pub fn repository_from_address(address: &str) -> Option<String> {
    let (host, path) = address.strip_prefix("https://")?.split_once('/')?;
    if host.is_empty() {
        return None;
    }
    let mut parts = path.split('/');
    let owner = parts.next()?;
    let name = parts.next()?;
    if !list::is_word(owner) || !list::is_word(name) {
        return None;
    }
    Some(format!(
        "https://{}/{owner}/{name}",
        host.to_ascii_lowercase()
    ))
}

/// The official larp's repository links: the host, owner and name of every larp file address of
/// `list`, in its order and without duplicates.
pub fn official_links(list: &List) -> Vec<String> {
    let mut links: Vec<String> = Vec::new();
    for larp in &list.larp {
        for address in &larp.file.addresses {
            if let Some(repository) = repository_from_address(address)
                && !links
                    .iter()
                    .any(|known| same_repository(known, &repository))
            {
                links.push(repository);
            }
        }
    }
    links
}

/// The repository's name, as its card shows it.
pub fn name_of(repository: &str) -> String {
    repository
        .rsplit_once('/')
        .map_or_else(|| repository.to_owned(), |(_, name)| name.to_owned())
}

/// The host and owner of `repository`, as the card's line shows them.
pub fn line_of(repository: &str) -> String {
    let rest = repository.strip_prefix("https://").unwrap_or(repository);
    match rest.split_once('/') {
        Some((host, rest)) => match rest.split_once('/') {
            Some((owner, _)) => format!("{host}/{owner}"),
            None => host.to_owned(),
        },
        None => rest.to_owned(),
    }
}

/// The one-line form of `repository`: `<name> (<host>/<owner>)`.
pub fn label_of(repository: &str) -> String {
    format!("{} ({})", name_of(repository), line_of(repository))
}

/// The id an own build of `repository` has: `larp-` and 32 hexadecimal digits of its source key,
/// the saves id the link of 0.1.0 had and the id a list build may not have.
pub fn id_of_repository(repository: &str) -> Option<String> {
    let repository = repository_link(repository)?;
    Some(repository_larp_id(own_source(&repository).key()))
}

/// Whether `id` has the form of an own build's id.
pub fn is_own_id(id: &str) -> bool {
    list::is_own_build_id(id)
}

/// The own build's `Build` for `repository`: id `larp-<32 hex>`, name the repository's name, line
/// `<host>/<owner>`, the program the entry names or `bin/larp.exe`, for this system.
pub fn build_of(repository: &str, program: Option<&str>) -> Option<Build> {
    let repository = repository_link(repository)?;
    let id = repository_larp_id(own_source(&repository).key());
    Some(Build {
        id,
        name: name_of(&repository),
        line: line_of(&repository),
        repository,
        executable: program.unwrap_or(LARP_EXECUTABLE).to_owned(),
        tag_prefix: None,
        tag_suffix: None,
        other_suffixes: Vec::new(),
        archive_name: None,
        archive_parts: None,
        systems: vec![THIS_SYSTEM],
        makers: Vec::new(),
        not_makers: Vec::new(),
        rules: list::Rules::default(),
        direct3d: None,
        engine: list::Engine::Larp,
    })
}

/// The rule that chooses an own build's archive in each release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRule {
    /// larp's own file names, chosen by `larp_asset` for this system and card maker every time.
    Larp,
    /// An archive's name with its release's tag written as `{tag}`, or the name as it is.
    Name(String),
}

impl FileRule {
    /// A name rule for `name`, when it is a file name that can be stored.
    pub fn name(name: &str) -> Option<Self> {
        valid_rule_name(name).then(|| Self::Name(name.to_owned()))
    }

    fn parse(text: &str) -> Option<Self> {
        if text == "larp" {
            Some(Self::Larp)
        } else {
            Self::name(text)
        }
    }

    fn text(&self) -> &str {
        match self {
            Self::Larp => "larp",
            Self::Name(name) => name,
        }
    }
}

/// A literal part of a file rule as stored: each brace doubled, so `{tag}` stays the one mark.
fn escape_rule(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '{' => escaped.push_str("{{"),
            '}' => escaped.push_str("}}"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// The file name `pattern` stands for with the mark written as `value`, or `None` when
/// `pattern` has a mark and none is given or a single brace stands outside a doubled pair and
/// the mark.
fn expand_rule(pattern: &str, value: Option<&str>) -> Option<String> {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some(character) = rest.chars().next() {
        if rest.starts_with("{{") {
            out.push('{');
            rest = &rest[2..];
        } else if rest.starts_with("}}") {
            out.push('}');
            rest = &rest[2..];
        } else if rest.starts_with(TAG_MARK) {
            out.push_str(value?);
            rest = &rest[TAG_MARK.len()..];
        } else if matches!(character, '{' | '}') {
            return None;
        } else {
            out.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    Some(out)
}

/// A file rule is a file name: non-empty, within [`MAX_RULE`], no path separator, no character
/// Windows refuses in a file name, no hidden character, at most one `{tag}` mark and every other
/// brace doubled.
fn valid_rule_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_RULE
        && !matches!(name, "." | "..")
        && !name
            .chars()
            .any(|character| list::is_hidden(character) || "\\/:*?\"<>|".contains(character))
        && {
            let bytes = name.as_bytes();
            let mut at = 0;
            let mut marks = 0;
            let mut ok = true;
            while at < bytes.len() {
                if name[at..].starts_with("{{") || name[at..].starts_with("}}") {
                    at += 2;
                } else if name[at..].starts_with(TAG_MARK) {
                    marks += 1;
                    at += TAG_MARK.len();
                    if marks > 1 {
                        ok = false;
                        break;
                    }
                } else if matches!(bytes[at], b'{' | b'}') {
                    ok = false;
                    break;
                } else if let Some(character) = name[at..].chars().next() {
                    at += character.len_utf8();
                } else {
                    ok = false;
                    break;
                }
            }
            ok
        }
}

impl Serialize for FileRule {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.text())
    }
}

impl<'de> Deserialize<'de> for FileRule {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom("not a file rule"))
    }
}

/// The first place `needle` occurs in `haystack`, without regard to ASCII case.
fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len())
        .find(|&at| hay[at..at + needle.len()].eq_ignore_ascii_case(needle))
}

/// `tag` without a leading `v` or `V`, when it has one and something follows it.
fn without_v(tag: &str) -> Option<&str> {
    let short = tag.strip_prefix('v').or_else(|| tag.strip_prefix('V'))?;
    (!short.is_empty()).then_some(short)
}

/// The rule a taken or picked archive `name` of the release tagged `tag` keeps: the tag as it
/// stands, without regard to case, replaced by `{tag}`; where the name does not hold it, the tag
/// without a leading `v`; where it holds neither, the name as it is.
pub fn rule_for(name: &str, tag: &str) -> FileRule {
    let marked = |at: usize, len: usize| {
        let mut text = String::with_capacity(name.len() + TAG_MARK.len());
        text.push_str(&escape_rule(&name[..at]));
        text.push_str(TAG_MARK);
        text.push_str(&escape_rule(&name[at + len..]));
        FileRule::Name(text)
    };
    if let Some(at) = find_ci(name, tag) {
        return marked(at, tag.len());
    }
    if let Some(short) = without_v(tag)
        && let Some(at) = find_ci(name, short)
    {
        return marked(at, short.len());
    }
    FileRule::Name(escape_rule(name))
}

/// Whether `name` is the archive `rule` fits in the release tagged `tag`: the rule with `{tag}`
/// filled by the tag, or by the tag without a leading `v`, in any case.
pub fn fits(rule: &FileRule, name: &str, tag: &str) -> bool {
    let FileRule::Name(pattern) = rule else {
        return false;
    };
    if let Some(literal) = expand_rule(pattern, None) {
        return name.eq_ignore_ascii_case(&literal);
    }
    if let Some(filled) = expand_rule(pattern, Some(tag))
        && name.eq_ignore_ascii_case(&filled)
    {
        return true;
    }
    without_v(tag).is_some_and(|short| {
        expand_rule(pattern, Some(short)).is_some_and(|filled| name.eq_ignore_ascii_case(&filled))
    })
}

/// One own-build entry: the repository, whether the person said yes, the file rule and the
/// program. An entry with a field this version does not know, or a field that is no valid one, is
/// not read at all and is kept in the settings as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnBuild {
    pub repository: String,
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_rule: Option<FileRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

impl OwnBuild {
    /// A new entry for the link `text`, confirmed or not, with no file rule or program yet.
    pub fn new(text: &str, confirmed: bool) -> Option<Self> {
        Some(Self {
            repository: repository_link(text)?,
            confirmed,
            file_rule: None,
            program: None,
        })
    }

    /// The entry the repository link of a 0.1.0 settings file becomes: the repository, larp's file
    /// rule and larp's program, with `confirmed` the person's yes.
    pub fn migrated(text: &str, confirmed: bool) -> Option<Self> {
        let mut entry = Self::new(text, confirmed)?;
        entry.file_rule = Some(FileRule::Larp);
        entry.program = Some(LARP_EXECUTABLE.to_owned());
        Some(entry)
    }

    /// Reads one stored entry: `None` for any entry this version does not read.
    fn read(value: Value) -> Option<Self> {
        serde_json::from_value::<Self>(value).ok()?.checked()
    }

    fn checked(mut self) -> Option<Self> {
        self.repository = repository_link(&self.repository)?;
        if let Some(program) = &self.program
            && !list::is_inside(program)
        {
            return None;
        }
        Some(self)
    }

    /// The id of the own build this entry is.
    pub fn id(&self) -> String {
        repository_larp_id(own_source(&self.repository).key())
    }

    /// The build this entry gives.
    pub fn build(&self) -> Option<Build> {
        build_of(&self.repository, self.program.as_deref())
    }

    /// The repository's name, line and one-line form.
    pub fn name(&self) -> String {
        name_of(&self.repository)
    }

    pub fn line(&self) -> String {
        line_of(&self.repository)
    }

    pub fn label(&self) -> String {
        label_of(&self.repository)
    }
}

/// One stored own-build entry: read, or kept as it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stored {
    Read(OwnBuild),
    Raw(Value),
}

/// The own builds a person added, in the order added. Read entries are the builds this version
/// can show and start; every other entry, and a list of another shape, stays as it is in the file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnBuilds {
    entries: Vec<Stored>,
    other: Option<Value>,
}

impl OwnBuilds {
    pub fn is_empty(&self) -> bool {
        self.other.is_none() && self.entries.is_empty()
    }

    /// The entries this version reads, in the order added.
    pub fn iter(&self) -> impl Iterator<Item = &OwnBuild> + '_ {
        self.entries.iter().filter_map(|stored| match stored {
            Stored::Read(entry) => Some(entry),
            Stored::Raw(_) => None,
        })
    }

    /// The entry of `repository`, compared without regard to case.
    pub fn find_repository(&self, repository: &str) -> Option<&OwnBuild> {
        self.iter()
            .find(|entry| same_repository(&entry.repository, repository))
    }

    /// The entry whose own build id is `id`.
    pub fn find_id(&self, id: &str) -> Option<&OwnBuild> {
        self.iter().find(|entry| entry.id() == id)
    }

    /// The repository of any entry of `id`, read or not, for naming a played build whose entry
    /// is damaged.
    pub fn repository_for_id(&self, id: &str) -> Option<String> {
        self.entries.iter().find_map(|stored| match stored {
            Stored::Read(entry) => (entry.id() == id).then(|| entry.repository.clone()),
            Stored::Raw(value) => {
                let repository = repository_link(value.get("repository")?.as_str()?)?;
                (id_of_repository(&repository).as_deref() == Some(id)).then_some(repository)
            }
        })
    }

    /// Adds an entry for `link` with its yes when the list has none for its repository yet, and
    /// gives the repository it stands for.
    pub fn add(&mut self, link: &str, confirmed: bool) -> Option<String> {
        let entry = OwnBuild::new(link, confirmed)?;
        if self.find_repository(&entry.repository).is_some() {
            return Some(entry.repository);
        }
        let repository = entry.repository.clone();
        self.push(entry).then_some(repository)
    }

    /// Adds the entry a settings file's repository link became, when the list has none for its
    /// repository yet. Whether it was added.
    pub fn add_migrated(&mut self, entry: OwnBuild) -> bool {
        if self.find_repository(&entry.repository).is_some() {
            return false;
        }
        self.push(entry)
    }

    fn push(&mut self, entry: OwnBuild) -> bool {
        if self.other.is_some() {
            return false;
        }
        self.entries.push(Stored::Read(entry));
        true
    }

    /// Keeps the person's yes for the own build whose repository is `repository` (without regard
    /// to case). Whether anything changed.
    pub fn confirm(&mut self, repository: &str) -> bool {
        for stored in &mut self.entries {
            if let Stored::Read(entry) = stored
                && same_repository(&entry.repository, repository)
                && !entry.confirmed
            {
                entry.confirmed = true;
                return true;
            }
        }
        false
    }

    /// Keeps the person's yes for the own build `id`. Whether anything changed.
    pub fn confirm_id(&mut self, id: &str) -> bool {
        let Some(entry) = self.find_id(id) else {
            return false;
        };
        let repository = entry.repository.clone();
        self.confirm(&repository)
    }

    /// Keeps `rule` as the file rule of the own build `id`. Whether anything changed.
    pub fn set_rule(&mut self, id: &str, rule: FileRule) -> bool {
        if FileRule::parse(rule.text()) != Some(rule.clone()) {
            return false;
        }
        for stored in &mut self.entries {
            if let Stored::Read(entry) = stored
                && entry.id() == id
                && entry.file_rule.as_ref() != Some(&rule)
            {
                entry.file_rule = Some(rule);
                return true;
            }
        }
        false
    }

    /// Keeps `program` as the program of the own build `id`. Whether anything changed.
    pub fn set_program(&mut self, id: &str, program: &str) -> bool {
        if !list::is_inside(program) {
            return false;
        }
        for stored in &mut self.entries {
            if let Stored::Read(entry) = stored
                && entry.id() == id
                && entry.program.as_deref() != Some(program)
            {
                entry.program = Some(program.to_owned());
                return true;
            }
        }
        false
    }

    /// Removes the own build `id` with its yes and gives its entry.
    pub fn remove(&mut self, id: &str) -> Option<OwnBuild> {
        let at = self.entries.iter().position(|stored| match stored {
            Stored::Read(entry) => entry.id() == id,
            Stored::Raw(_) => false,
        })?;
        match self.entries.remove(at) {
            Stored::Read(entry) => Some(entry),
            Stored::Raw(_) => None,
        }
    }

    /// `mine`, read from the file as `read` when it was opened, joined with what the file holds
    /// by now (`file`) entry by entry, by repository without regard to case: an entry a window
    /// removed goes, an entry it added goes at the end, and a changed entry keeps its change.
    pub fn on_top_of(mine: Self, read: &Self, file: Self) -> Self {
        if mine.other.is_some() || read.other.is_some() || file.other.is_some() {
            return if mine == *read { file } else { mine };
        }
        let key = |stored: &Stored| -> Option<String> {
            match stored {
                Stored::Read(entry) => Some(entry.repository.to_ascii_lowercase()),
                Stored::Raw(value) => value
                    .get("repository")
                    .and_then(Value::as_str)
                    .and_then(repository_link)
                    .map(|repository| repository.to_ascii_lowercase()),
            }
        };
        let has = |entries: &[Stored], keyed: &str| {
            entries
                .iter()
                .any(|stored| key(stored).as_deref() == Some(keyed))
        };
        let mut kept: Vec<Stored> = file
            .entries
            .into_iter()
            .filter(|stored| match key(stored) {
                Some(keyed) => has(&mine.entries, &keyed) || !has(&read.entries, &keyed),
                None => mine.entries.contains(stored) || !read.entries.contains(stored),
            })
            .collect();
        for stored in mine.entries {
            let Some(keyed) = key(&stored) else {
                if !read.entries.contains(&stored) && !kept.contains(&stored) {
                    kept.push(stored);
                }
                continue;
            };
            let unchanged = read
                .entries
                .iter()
                .find(|old| key(old).as_deref() == Some(keyed.as_str()))
                == Some(&stored);
            if unchanged {
                continue;
            }
            match kept
                .iter_mut()
                .find(|kept| key(kept).as_deref() == Some(keyed.as_str()))
            {
                Some(existing) => *existing = stored,
                None => kept.push(stored),
            }
        }
        Self {
            entries: kept,
            other: None,
        }
    }
}

impl Serialize for OwnBuilds {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(other) = &self.other {
            return other.serialize(serializer);
        }
        let items: Vec<Value> = self
            .entries
            .iter()
            .map(|stored| match stored {
                Stored::Read(entry) => {
                    serde_json::to_value(entry).expect("an own-build entry serializes")
                }
                Stored::Raw(value) => value.clone(),
            })
            .collect();
        items.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for OwnBuilds {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(deserializer)? {
            Value::Array(items) => Self {
                entries: items
                    .into_iter()
                    .map(|item| match OwnBuild::read(item.clone()) {
                        Some(entry) => Stored::Read(entry),
                        None => Stored::Raw(item),
                    })
                    .collect(),
                other: None,
            },
            other => Self {
                entries: Vec::new(),
                other: Some(other),
            },
        })
    }
}

/// One archive row of a release's file list: its name and its size in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnFile {
    pub name: String,
    pub size: u64,
    pub(crate) rule: FileRule,
    pub(crate) choice: OwnChoice,
}

/// A chosen archive: the release to install and the mark the API gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnChoice {
    pub(crate) release: Release,
    pub(crate) mark: Mark,
}

impl OwnChoice {
    /// The release to install.
    pub fn release(&self) -> &Release {
        &self.release
    }
}

/// What an own build's lookup found in its newest stable release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnLookup {
    /// The release's tag.
    pub version: String,
    /// Every archive the release offers for a row, in the host's order.
    pub rows: Vec<OwnFile>,
    /// The archive the stored rule or the one-archive rule took; `None` while the person picks.
    pub chosen: Option<OwnChoice>,
    /// The rule to store in the entry when the lookup took the archive and the entry had none.
    pub store_rule: Option<FileRule>,
    /// The entry already had a rule, so a failed match asks "Which file of <version>?".
    pub had_rule: bool,
}

impl OwnLookup {
    /// The row called `name`, with the release to install and the rule the pick keeps.
    pub fn pick(&self, name: &str) -> Option<OwnChoice> {
        self.rows
            .iter()
            .find(|row| row.name == name)
            .map(|row| row.choice.clone())
    }

    /// The rule picking the row called `name` keeps.
    pub fn rule_of(&self, name: &str) -> Option<FileRule> {
        self.rows
            .iter()
            .find(|row| row.name == name)
            .map(|row| row.rule.clone())
    }
}

/// A release's archive before its checks: one archive, or a numbered set under its base name.
struct Candidate {
    name: String,
    size: u64,
    download: Download,
    archive: Archive,
    mark: Mark,
}

/// The archives a release offers a person, in the host's order: an archive that is not for another
/// system or the source, and not an `-UPDATE.zip`; a numbered set is one archive called `<name>`
/// with the size of all its parts.
fn archives(assets: &[RawAsset]) -> Vec<Candidate> {
    // Numbered parts by their base name, in their asset order.
    let mut numbered: Vec<(String, Vec<(u16, &RawAsset)>)> = Vec::new();
    for asset in assets {
        let Some(base) = numbered_base(&asset.name) else {
            continue;
        };
        match numbered.iter_mut().find(|(known, _)| *known == base) {
            Some((_, parts)) => parts.push((numbered_index(&asset.name), asset)),
            None => numbered.push((base.to_owned(), vec![(numbered_index(&asset.name), asset)])),
        }
    }
    let mut done: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    for asset in assets {
        if let Some(base) = numbered_base(&asset.name) {
            if done.contains(&base) {
                continue;
            }
            done.push(base);
            let Some((_, parts)) = numbered.iter().find(|(name, _)| name == base) else {
                continue;
            };
            if assets.iter().any(|other| other.name == base) {
                continue;
            }
            if let Some(candidate) = numbered_archive(base, parts) {
                found.push(candidate);
            }
            continue;
        }
        if let Some(candidate) = single_archive(asset) {
            found.push(candidate);
        }
    }
    found.retain(|candidate| allowed(&candidate.name));
    found
}

/// The base name of a numbered part: `<base>` of `<base>.001`, three digits.
pub(super) fn numbered_base(name: &str) -> Option<&str> {
    let (base, digits) = name.rsplit_once('.')?;
    (digits.len() == 3 && digits.bytes().all(|byte| byte.is_ascii_digit())).then_some(base)
}

fn numbered_index(name: &str) -> u16 {
    name.rsplit_once('.')
        .and_then(|(_, digits)| digits.parse().ok())
        .unwrap_or(0)
}

/// A numbered set as one archive when it is one: `<name>.001` through `<name>.00N`, three digits,
/// no gap, at least two, no `<name>` beside it, each part of some bytes.
fn numbered_archive(base: &str, parts: &[(u16, &RawAsset)]) -> Option<Candidate> {
    let (_, archive) = archive_of(base)?;
    let count = u16::try_from(parts.len()).ok()?;
    if count < 2 {
        return None;
    }
    let mut slots: Vec<Option<&RawAsset>> = vec![None; usize::from(count)];
    let mut size = 0_u64;
    for &(index, asset) in parts {
        if index == 0 || index > count || asset.size == 0 {
            return None;
        }
        let slot = slots.get_mut(usize::from(index - 1))?;
        if slot.replace(asset).is_some() {
            return None;
        }
        size = size.checked_add(asset.size)?;
    }
    let ordered: Vec<&RawAsset> = slots.into_iter().collect::<Option<Vec<_>>>()?;
    let marks: Vec<Mark> = ordered.iter().map(|asset| asset.mark()).collect();
    let parts: Vec<Asset> = ordered.into_iter().map(RawAsset::file).collect();
    Some(Candidate {
        name: base.to_owned(),
        size,
        download: Download::Split(Split {
            name: base.to_owned(),
            parts,
        }),
        archive,
        mark: Mark {
            id: None,
            size,
            digest: None,
            updated: None,
            created: None,
            parts: Some(marks),
        },
    })
}

fn single_archive(asset: &RawAsset) -> Option<Candidate> {
    let (_, archive) = archive_of(&asset.name)?;
    Some(Candidate {
        name: asset.name.clone(),
        size: asset.size,
        download: Download::Single(asset.browser_download_url.clone()),
        archive,
        mark: asset.mark(),
    })
}

/// Whether an archive name is one a build can take: not another system's or the source's, and no
/// `-UPDATE.zip`.
fn allowed(name: &str) -> bool {
    if ends_with(name, "-UPDATE.zip") {
        return false;
    }
    let Some((stem, _)) = archive_of(name) else {
        return false;
    };
    !stem
        .split(|character: char| !character.is_ascii_alphanumeric())
        .map(str::to_ascii_lowercase)
        .any(|part| OTHER_SYSTEMS.contains(&part.as_str()) || SOURCE.contains(&part.as_str()))
}

/// One archive of the release as a release, with its address and sums list checked.
fn package_of(
    assets: &[RawAsset],
    candidate: Candidate,
    build: &Build,
    version: &str,
    published: u64,
    fraction: &str,
) -> Result<(Release, Mark), Unfit> {
    let good_address = match &candidate.download {
        Download::Single(address) => release::takes_address(address),
        Download::Split(split) => split
            .parts
            .iter()
            .all(|part| release::takes_address(&part.address)),
    };
    if !good_address {
        return Err(Unfit::Address(candidate.name));
    }
    let sums = release::sums_for(assets, &candidate.name)?;
    if let Some(sums) = &sums
        && !release::takes_address(&sums.list.address)
    {
        return Err(Unfit::Address(candidate.name));
    }
    if !(1..=release::MAX_SIZE).contains(&candidate.size) {
        return Err(Unfit::BadSize(candidate.name, candidate.size));
    }
    let release = Release {
        version: version.to_owned(),
        published,
        fraction: fraction.to_owned(),
        asset: candidate.name,
        size: candidate.size,
        source: Source::of(build).key(),
        download: candidate.download,
        sums,
        archive: candidate.archive,
    };
    Ok((release, candidate.mark))
}

/// Chooses the release's archive for `build` on `system` and a card of `maker`, under `rule`:
/// the stored rule when the entry has one, else larp's rule when `larp_asset` finds one file,
/// else the one archive, else rows for the person to pick.
pub(super) fn package(
    release: &RawRelease,
    build: &Build,
    rule: Option<&FileRule>,
    system: System,
    maker: Option<CardMaker>,
    published: u64,
    fraction: &str,
) -> Result<OwnLookup, Unfit> {
    let assets = &release.assets;
    let tag = &release.tag_name;
    let mut rows: Vec<OwnFile> = Vec::new();
    for candidate in archives(assets) {
        let name = candidate.name.clone();
        let (chosen, mark) = package_of(assets, candidate, build, tag, published, fraction)?;
        let size = chosen.size;
        rows.push(OwnFile {
            name: name.clone(),
            size,
            rule: rule_for(&name, tag),
            choice: OwnChoice {
                release: chosen,
                mark,
            },
        });
    }
    let had_rule = rule.is_some();
    // larp's file, when `larp_asset` finds exactly one for this system and card: it may be an
    // archive no row lists (a file for this system whose name names a system).
    let larp_pick = |rows: &[OwnFile]| -> Result<Option<OwnChoice>, Unfit> {
        let mut matches = assets
            .iter()
            .filter(|asset| larp_asset(&asset.name, system, maker));
        let Some(one) = matches.next() else {
            return Ok(None);
        };
        if matches.next().is_some() {
            return Ok(None);
        }
        if let Some(row) = rows.iter().find(|row| row.name == one.name) {
            return Ok(Some(row.choice.clone()));
        }
        let Some(candidate) = single_archive(one) else {
            return Ok(None);
        };
        let (chosen, mark) = package_of(assets, candidate, build, tag, published, fraction)?;
        Ok(Some(OwnChoice {
            release: chosen,
            mark,
        }))
    };
    match rule {
        Some(FileRule::Larp) => {
            let chosen = larp_pick(&rows)?;
            if chosen.is_none() && rows.is_empty() {
                return Err(Unfit::NoArchive);
            }
            Ok(OwnLookup {
                version: tag.clone(),
                rows,
                chosen,
                store_rule: None,
                had_rule,
            })
        }
        Some(rule @ FileRule::Name(_)) => {
            let matched: Vec<OwnChoice> = rows
                .iter()
                .filter(|row| fits(rule, &row.name, tag))
                .map(|row| row.choice.clone())
                .collect();
            if rows.is_empty() {
                return Err(Unfit::NoArchive);
            }
            let chosen = match matched.as_slice() {
                [one] => Some(one.clone()),
                _ => None,
            };
            Ok(OwnLookup {
                version: tag.clone(),
                rows,
                chosen,
                store_rule: None,
                had_rule,
            })
        }
        None => {
            if let Some(chosen) = larp_pick(&rows)? {
                return Ok(OwnLookup {
                    version: tag.clone(),
                    rows,
                    chosen: Some(chosen),
                    store_rule: Some(FileRule::Larp),
                    had_rule,
                });
            }
            if rows.is_empty() {
                return Err(Unfit::NoArchive);
            }
            if let [one] = rows.as_slice() {
                let rule = one.rule.clone();
                let chosen = one.choice.clone();
                return Ok(OwnLookup {
                    version: tag.clone(),
                    rows,
                    chosen: Some(chosen),
                    store_rule: Some(rule),
                    had_rule,
                });
            }
            Ok(OwnLookup {
                version: tag.clone(),
                rows,
                chosen: None,
                store_rule: None,
                had_rule,
            })
        }
    }
}

/// What an unpacked release's programs are, and which one it takes.
pub(crate) enum Pick {
    /// The path below the release root to start.
    One(String),
    /// Several programs: the person picks one of these paths below the root, in archive order.
    Ask(Vec<String>),
    /// No program for Windows is in the release.
    None,
}

/// The programs an unpacked version holds below its release root, in the archive's order: files
/// whose name ends in `.exe` in any case and whose first two bytes are `MZ`. The root is the
/// archive's top, or its one wrapper folder when `named` is found there.
pub(crate) fn programs(version: &Path, files: &Path, named: &str) -> Vec<String> {
    let Some(entries) = crate::engine::fetch::record::files_of(version) else {
        return Vec::new();
    };
    let named_path = Path::new(named);
    let at_top = files.join(named_path).is_file();
    let wrapper = super::only_folder(files);
    let in_wrapper = wrapper
        .as_ref()
        .filter(|folder| folder.join(named_path).is_file());
    let strip: Option<&Path> = if at_top {
        None
    } else {
        match &in_wrapper {
            Some(folder) => folder.strip_prefix(files).ok(),
            None => wrapper
                .as_ref()
                .and_then(|folder| folder.strip_prefix(files).ok()),
        }
    };
    let mut found = Vec::new();
    for entry in entries {
        let text: String = entry
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let path = Path::new(&text);
        let relative = match strip {
            Some(prefix) => match path.strip_prefix(prefix) {
                Ok(inner) => inner,
                Err(_) => continue,
            },
            None => path,
        };
        let relative: String = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        // A record names no program outside these names, so it could not be read again.
        if !relative.to_ascii_lowercase().ends_with(".exe") || !list::is_inside(&relative) {
            continue;
        }
        let mut head = [0_u8; 2];
        let is_program = File::open(files.join(path))
            .and_then(|mut file| file.read_exact(&mut head))
            .is_ok_and(|()| &head == b"MZ");
        if is_program {
            found.push(relative);
        }
    }
    found
}

/// Which program an unpacked release takes: the one the entry already names when it is there,
/// else `bin/larp.exe`, else the only one there is; several ask, none is none.
pub(crate) fn choose(programs: &[String], named: &str) -> Pick {
    if programs.is_empty() {
        return Pick::None;
    }
    if let Some(found) = programs.iter().find(|path| same_path(path, named)) {
        return Pick::One(found.clone());
    }
    if let Some(found) = programs
        .iter()
        .find(|path| same_path(path, LARP_EXECUTABLE))
    {
        return Pick::One(found.clone());
    }
    match programs {
        [one] => Pick::One(one.clone()),
        _ => Pick::Ask(programs.to_vec()),
    }
}

/// Whether two paths below a release root are the same file: Windows ignores case.
fn same_path(one: &str, other: &str) -> bool {
    let mut left = one.split('/');
    let mut right = other.split('/');
    loop {
        match (left.next(), right.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) if super::is_called(OsStr::new(a), b) => {}
            _ => return false,
        }
    }
}
