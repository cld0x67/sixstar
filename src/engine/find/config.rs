//! Reading a game config: the exes it names, or why it cannot be used.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use quick_xml::XmlVersion;
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesPI, BytesRef, BytesStart, BytesText, Event};
use quick_xml::name::QName;
use quick_xml::reader::Reader;

use super::{Cancel, Stop};

/// The file whose presence makes a folder a game folder.
pub const CONFIG_FILE: &str = "MicrosoftGame.Config";

/// The largest game config a search reads, in bytes.
pub const CONFIG_LIMIT: u64 = 1_000_000;

/// How much of a config is read between two looks at the cancel handle.
const CHUNK: u64 = 64 * 1024;

/// What XML counts as white space, which is less than Unicode does.
const BLANK: [char; 4] = [' ', '\t', '\r', '\n'];

/// Why a game config could not be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigProblem {
    /// The file is larger than [`CONFIG_LIMIT`].
    #[error("the game config is larger than 1 MB")]
    TooLarge,
    /// The file holds a document type definition, which is never read.
    #[error("the game config holds a document type definition")]
    DocumentType,
    /// The file could not be read.
    #[error("the game config cannot be read: {0}")]
    Unreadable(io::ErrorKind),
    /// The file is not UTF-8 text.
    #[error("the game config is not UTF-8 text")]
    NotUtf8,
    /// The file is not well-formed XML.
    #[error("the game config is not valid XML: {0}")]
    Xml(String),
}

/// The exe names a config gives, or why it cannot be used.
pub(super) type Config = Result<Vec<String>, ConfigProblem>;

/// Why reading a config gave no names.
enum Unread {
    Stopped(Stop),
    Unusable(ConfigProblem),
}

impl From<Stop> for Unread {
    fn from(stop: Stop) -> Self {
        Self::Stopped(stop)
    }
}

impl From<ConfigProblem> for Unread {
    fn from(problem: ConfigProblem) -> Self {
        Self::Unusable(problem)
    }
}

impl From<io::Error> for Unread {
    fn from(error: io::Error) -> Self {
        Self::Unusable(ConfigProblem::Unreadable(error.kind()))
    }
}

/// Reads the config at a path, or nothing when no regular file is there.
pub(super) fn read(path: &Path, cancel: &Cancel) -> Result<Option<Config>, Stop> {
    match read_names(path, cancel, &mut Title::default()) {
        Ok(names) => Ok(names.map(Ok)),
        Err(Unread::Unusable(problem)) => Ok(Some(Err(problem))),
        Err(Unread::Stopped(stop)) => Err(stop),
    }
}

/// Reads the title from the original game folder, before the exe is joined to it.
///
/// # Errors
///
/// A missing or unreadable config must not redirect a start to another title.
pub fn title_id(folder: &Path) -> Result<u32, ConfigProblem> {
    let read = || -> Result<_, Unread> {
        let mut path = None;
        for (index, entry) in folder.read_dir()?.enumerate() {
            if index >= super::ENTRY_LIMIT {
                return Err(broken("too many files beside the game config").into());
            }
            let entry = entry?;
            if super::same_name(&entry.file_name(), CONFIG_FILE.as_ref())
                && path.replace(entry.path()).is_some()
            {
                return Err(broken("more than one game config").into());
            }
        }
        let path = path.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let mut title = Title::default();
        read_names(&path, &Cancel::new(), &mut title)?
            .ok_or_else(|| broken("the game config is not a regular file"))?;
        title.number().map_err(Unread::from)
    };
    read().map_err(|error| match error {
        Unread::Unusable(problem) => problem,
        Unread::Stopped(_) => ConfigProblem::Unreadable(io::ErrorKind::Interrupted),
    })
}

#[derive(Default)]
struct Title {
    game: bool,
    inside: bool,
    text: Option<String>,
    ambiguous: bool,
}

impl Title {
    fn start(&mut self, depth: usize, name: &str, empty: bool) {
        if depth == 0 {
            self.game = name == "Game";
        } else if self.game && depth == 1 && name == "TitleId" {
            self.ambiguous |= self.text.replace(String::new()).is_some();
            self.inside = !empty;
        } else if self.inside {
            self.ambiguous = true;
        }
    }

    fn push(&mut self, text: &str) {
        if self.inside
            && let Some(value) = &mut self.text
        {
            value.push_str(text);
        }
    }

    fn number(&self) -> Result<u32, ConfigProblem> {
        let Some(text) = &self.text else {
            return Ok(0);
        };
        let hex = text.trim_matches(BLANK);
        if self.ambiguous || hex.len() > 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(broken("the title ID is not one hexadecimal number"));
        }
        u32::from_str_radix(hex, 16).map_err(|_| broken("the title ID is empty"))
    }
}

fn read_names(
    path: &Path,
    cancel: &Cancel,
    title: &mut Title,
) -> Result<Option<Vec<String>>, Unread> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() {
        return Ok(None);
    }
    if metadata.len() > CONFIG_LIMIT {
        return Err(ConfigProblem::TooLarge.into());
    }
    if super::is_offline(&metadata) {
        return Err(super::offline().into());
    }
    let mut file = File::open(path)?.take(CONFIG_LIMIT + 1);
    let mut bytes = Vec::new();
    loop {
        cancel.check()?;
        if file.by_ref().take(CHUNK).read_to_end(&mut bytes)? == 0 {
            break;
        }
    }
    if bytes.len() as u64 > CONFIG_LIMIT {
        return Err(ConfigProblem::TooLarge.into());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| ConfigProblem::NotUtf8)?;
    exe_names(text, cancel, title).map(Some)
}

/// Reads the non-development exe names out of a config's `ExecutableList`.
///
/// The reader leaves several of XML's rules unchecked, so each event is checked
/// here: a damaged config must give a reason, never half of its names.
fn exe_names(text: &str, cancel: &Cancel, title: &mut Title) -> Result<Vec<String>, Unread> {
    if !text.chars().all(is_xml_char) {
        return Err(broken("it holds a character XML does not allow").into());
    }
    let mut reader = Reader::from_str(text);
    reader.config_mut().check_comments = true;
    let mut names = Vec::new();
    let mut depth: usize = 0;
    let mut list_depth: Option<usize> = None;
    let mut roots: usize = 0;
    let mut first = true;
    loop {
        cancel.check()?;
        let event = reader
            .read_event()
            .map_err(|error| broken(error.to_string()))?;
        match &event {
            Event::Start(tag) => title.start(depth, tag.name().as_ref(), false),
            Event::Empty(tag) => title.start(depth, tag.name().as_ref(), true),
            Event::End(_) if depth == 2 => title.inside = false,
            Event::Text(text) => title.push(text),
            Event::CData(text) => title.push(text),
            Event::GeneralRef(reference) if title.inside => {
                let character = reference
                    .resolve_char_ref()
                    .map_err(|error| broken(error.to_string()))?;
                if let Some(character) = character {
                    title.push(character.encode_utf8(&mut [0; 4]));
                } else {
                    title.ambiguous = true;
                }
            }
            _ => {}
        }
        match event {
            Event::Eof => break,
            Event::Start(start) => {
                let attributes = element(&start)?;
                if depth == 0 {
                    roots += 1;
                }
                if start.name().as_ref() == "ExecutableList" {
                    if list_depth.is_none() {
                        list_depth = Some(depth);
                    }
                } else if list_depth.is_some_and(|list| depth == list + 1)
                    && start.name().as_ref() == "Executable"
                {
                    names.extend(held_exe_name(attributes));
                }
                depth += 1;
            }
            Event::Empty(empty) => {
                let attributes = element(&empty)?;
                if depth == 0 {
                    roots += 1;
                }
                if list_depth.is_some_and(|list| depth == list + 1)
                    && empty.name().as_ref() == "Executable"
                {
                    names.extend(held_exe_name(attributes));
                }
            }
            Event::End(_) => {
                let Some(outer) = depth.checked_sub(1) else {
                    return Err(broken("a closing tag without an opening one").into());
                };
                depth = outer;
                if list_depth == Some(depth) {
                    list_depth = None;
                }
            }
            Event::DocType(_) => return Err(ConfigProblem::DocumentType.into()),
            Event::Decl(declaration) if first => declared(&declaration)?,
            Event::Decl(_) => {
                return Err(broken("an XML declaration that is not at the start").into());
            }
            Event::PI(instruction) => instructed(&instruction)?,
            Event::Text(text) => written(&text, depth)?,
            Event::CData(_) | Event::GeneralRef(_) if depth == 0 => {
                return Err(broken("text outside the root element").into());
            }
            Event::GeneralRef(reference) => referred(&reference)?,
            Event::CData(_) | Event::Comment(_) => {}
        }
        first = false;
    }
    if roots != 1 {
        return Err(broken("it does not hold exactly one root element").into());
    }
    if depth != 0 {
        return Err(broken("an element is not closed").into());
    }
    Ok(names)
}

fn broken(reason: impl Into<String>) -> ConfigProblem {
    ConfigProblem::Xml(reason.into())
}

/// The name one `Executable` element gives, unless it is development only.
fn held_exe_name(attributes: Vec<(&str, String)>) -> Option<String> {
    let mut name = None;
    for (key, value) in attributes {
        match key {
            "Name" => name = Some(value),
            "IsDevOnly" if matches!(value.to_ascii_lowercase().as_str(), "true" | "1") => {
                return None;
            }
            _ => {}
        }
    }
    name
}

/// Checks one opening tag and gives its attributes.
fn element<'a>(tag: &'a BytesStart<'_>) -> Result<Vec<(&'a str, String)>, ConfigProblem> {
    if !is_name(tag.name().as_ref()) {
        return Err(broken("an element has no valid name"));
    }
    attributes(tag.attributes_raw())
}

/// Reads `name="value"` pairs, each with white space before it, the way XML
/// writes them in an element and in its own declaration.
fn attributes(raw: &str) -> Result<Vec<(&str, String)>, ConfigProblem> {
    let mut pairs = Vec::new();
    let mut seen = HashSet::new();
    let mut rest = raw;
    loop {
        let pair = rest.trim_start_matches(BLANK);
        if pair.is_empty() {
            return Ok(pairs);
        }
        let Some((name, after)) = pair.split_once('=') else {
            return Err(broken("an attribute has no value"));
        };
        let name = name.trim_end_matches(BLANK);
        if pair.len() == rest.len() || !is_name(name) {
            return Err(broken("an attribute has no valid name"));
        }
        if !seen.insert(name) {
            return Err(broken("an element holds one attribute twice"));
        }
        let after = after.trim_start_matches(BLANK);
        let quoted = ['"', '\'']
            .into_iter()
            .find_map(|quote| after.strip_prefix(quote)?.split_once(quote));
        let Some((value, after)) = quoted else {
            return Err(broken("an attribute's value is not quoted"));
        };
        pairs.push((name, unescaped(name, value)?));
        rest = after;
    }
}

/// One attribute's value, entity references unescaped.
fn unescaped(name: &str, value: &str) -> Result<String, ConfigProblem> {
    if value.contains('<') {
        return Err(broken("an attribute's value holds a <"));
    }
    let attribute = Attribute {
        key: QName(name),
        value: Cow::Borrowed(value),
    };
    let value = attribute
        .normalized_value(XmlVersion::Implicit1_0)
        .map_err(|error| broken(error.to_string()))?;
    if !value.chars().all(is_xml_char) {
        return Err(broken("it names a character XML does not allow"));
    }
    Ok(value.into_owned())
}

/// Checks the `<?xml ..?>` line.
fn declared(declaration: &str) -> Result<(), ConfigProblem> {
    let is_version = |value: &str| {
        value.strip_prefix("1.").is_some_and(|minor| {
            !minor.is_empty() && minor.chars().all(|digit| digit.is_ascii_digit())
        })
    };
    let is_encoding = |value: &str| {
        value.starts_with(|first: char| first.is_ascii_alphabetic())
            && value
                .chars()
                .all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'))
    };
    let pairs = attributes(declaration.strip_prefix("xml").unwrap_or(declaration))?;
    let mut pairs = pairs.iter().map(|(name, value)| (*name, value.as_str()));
    let has_version = matches!(pairs.next(), Some(("version", value)) if is_version(value));
    let mut next = pairs.next();
    if matches!(next, Some(("encoding", value)) if is_encoding(value)) {
        next = pairs.next();
    }
    if matches!(next, Some(("standalone", "yes" | "no"))) {
        next = pairs.next();
    }
    if has_version && next.is_none() {
        Ok(())
    } else {
        Err(broken("its XML declaration is not valid"))
    }
}

/// Checks one processing instruction, which nothing here carries out.
fn instructed(instruction: &BytesPI<'_>) -> Result<(), ConfigProblem> {
    let target = instruction.target();
    if is_name(target) && !target.eq_ignore_ascii_case("xml") {
        Ok(())
    } else {
        Err(broken("a processing instruction has no valid name"))
    }
}

fn written(text: &BytesText<'_>, depth: usize) -> Result<(), ConfigProblem> {
    if depth == 0 && !text.trim_matches(BLANK).is_empty() {
        return Err(broken("text outside the root element"));
    }
    if text.contains("]]>") {
        return Err(broken("text holds a ]]> that ends nothing"));
    }
    Ok(())
}

/// Checks one `&..;` in text: without a document type definition, only a
/// character's number and XML's own five names mean something.
fn referred(reference: &BytesRef<'_>) -> Result<(), ConfigProblem> {
    let character = reference
        .resolve_char_ref()
        .map_err(|error| broken(error.to_string()))?;
    let known = match character {
        Some(character) => is_xml_char(character),
        None => resolve_xml_entity(reference).is_some(),
    };
    if known {
        Ok(())
    } else {
        Err(broken("it names a character or entity that does not exist"))
    }
}

/// `Char` in XML 1.0, section 2.2.
fn is_xml_char(character: char) -> bool {
    matches!(character, '\t' | '\n' | '\r' | '\u{20}'..='\u{FFFD}' | '\u{10000}'..)
}

/// `Name` in XML 1.0, section 2.3.
fn is_name(name: &str) -> bool {
    name.starts_with(is_name_start) && name.chars().all(is_name_char)
}

fn is_name_start(character: char) -> bool {
    matches!(
        character,
        ':' | '_'
            | 'A'..='Z'
            | 'a'..='z'
            | '\u{C0}'..='\u{D6}'
            | '\u{D8}'..='\u{F6}'
            | '\u{F8}'..='\u{2FF}'
            | '\u{370}'..='\u{37D}'
            | '\u{37F}'..='\u{1FFF}'
            | '\u{200C}'..='\u{200D}'
            | '\u{2070}'..='\u{218F}'
            | '\u{2C00}'..='\u{2FEF}'
            | '\u{3001}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FDCF}'
            | '\u{FDF0}'..='\u{FFFD}'
            | '\u{10000}'..='\u{EFFFF}'
    )
}

fn is_name_char(character: char) -> bool {
    is_name_start(character)
        || matches!(
            character,
            '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}'
        )
}
