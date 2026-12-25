//! A text without the person's names: their home folder, user name and computer name in every
//! spelling, email addresses, web addresses, and the sources they added.

use std::cmp::Reverse;
use std::fmt::Write as _;
use std::ops::Range;
use std::path::Path;

use unicode_normalization::UnicodeNormalization as _;

use super::credentials::Credentials;
use super::lines::readable;
use super::report::Person;
use super::spelling::{self, Letter};
use crate::engine::state;

const HOME: &str = "~";
const USER: &str = "<user>";
const HOST: &str = "<host>";
const ADDRESS: &str = "<address>";
const EMAIL: &str = "<email>";

/// The folders homes lie in: a home that ends in one of these is not named after its person.
const SHARED_FOLDERS: [&str; 2] = ["home", "users"];

/// What a report leaves out.
#[derive(Debug, Default)]
pub(super) struct Filter {
    /// The home folder as the system names it and as its links resolve, folder by folder.
    homes: Vec<Vec<Name>>,
    names: Vec<(Name, &'static str)>,
    /// The hosts and repositories of the sources the person added.
    sources: Vec<Vec<char>>,
    /// A name holds a letter beyond ASCII, which a broken text can show in part.
    beyond_ascii: bool,
}

/// A name in small letters, and what its short form of eight letters begins with.
#[derive(Debug, PartialEq, Eq)]
struct Name {
    whole: Vec<char>,
    /// With each accent as a letter of its own, as macOS and some drives write file names.
    apart: Vec<char>,
    /// Windows writes `Jane Doe` as `JANEDO~1` where a program asks for short paths.
    short: Vec<char>,
}

/// A part of a text to replace, and what stands there instead.
type Part = (Range<usize>, &'static str);

impl Filter {
    pub(super) fn new<'a>(person: &Person, sources: impl IntoIterator<Item = &'a str>) -> Self {
        let mut homes: Vec<Vec<Name>> = Vec::new();
        let mut names = Names::default();
        names.add(&person.host, HOST);
        if let Some((machine, _)) = person.host.split_once('.') {
            names.add(machine, HOST);
        }
        names.add(&person.user, USER);
        // Programs write a home behind a link either way.
        for home in [person.home.clone(), state::resolve(&person.home)] {
            let folders = folders(&home);
            if let Some(last) = folders.last()
                && !SHARED_FOLDERS
                    .iter()
                    .any(|shared| last.eq_ignore_ascii_case(shared))
            {
                names.add(last, USER);
            }
            let folders: Vec<Name> = folders.iter().map(|name| Name::new(name)).collect();
            if !folders.is_empty() && !homes.contains(&folders) {
                homes.push(folders);
            }
        }
        let beyond_ascii = homes
            .iter()
            .flatten()
            .chain(names.0.iter().map(|(name, _)| name))
            .any(|name| !name.whole.iter().all(char::is_ascii));
        Self {
            homes,
            names: names.0,
            sources: words_of(sources),
            beyond_ascii,
        }
    }

    /// Takes out web addresses and `sources` alone.
    pub(super) fn of_sources<'a>(sources: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            sources: words_of(sources),
            ..Self::default()
        }
    }

    /// A log's text: its lines without terminal colours and names, and a mark in the place of
    /// lines that may hold a credential, or a name in a form nobody can read.
    pub(super) fn log(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut credentials = Credentials::default();
        let mut left_out = 0_usize;
        for line in text.lines() {
            let kept = (!self.is_unreadable(line))
                .then(|| self.hide(&readable(line.as_bytes(), false)))
                .filter(|line| !credentials.take(line));
            if let Some(line) = kept {
                put_mark(&mut out, &mut left_out);
                out.push_str(&line);
                out.push('\n');
            } else {
                left_out += 1;
            }
        }
        put_mark(&mut out, &mut left_out);
        out
    }

    /// `text` with a stand-in for each name and address in it.
    pub(super) fn hide(&self, text: &str) -> String {
        let mut parts: Vec<Part> = Vec::new();
        for letters in spelling::readings(text) {
            self.find(&letters, &mut parts);
        }
        parts.sort_by_key(|(part, _)| (part.start, Reverse(part.end)));
        let mut out = String::with_capacity(text.len());
        let mut done = 0;
        let mut parts = parts.into_iter().peekable();
        while let Some((mut part, mut stand_in)) = parts.next() {
            let mut longest = part.len();
            while let Some((next, other)) = parts.next_if(|(next, _)| next.start < part.end) {
                if next.len() > longest {
                    longest = next.len();
                    stand_in = other;
                }
                part.end = part.end.max(next.end);
            }
            out.push_str(&text[done..part.start]);
            out.push_str(stand_in);
            done = part.end;
        }
        out.push_str(&text[done..]);
        out
    }

    /// Whether `line` is a broken or wide text that can show a name beyond ASCII in part, where no
    /// search finds it.
    fn is_unreadable(&self, line: &str) -> bool {
        self.beyond_ascii
            && (line.contains(['\0', char::REPLACEMENT_CHARACTER])
                || ["\\u0000", "\\x00", "\\0"]
                    .iter()
                    .any(|zero| line.matches(zero).count() > 1))
    }

    fn find(&self, letters: &[Letter], parts: &mut Vec<Part>) {
        let mut put = |from: usize, to: usize, stand_in| {
            if let Some(found) = letters.get(from..to).filter(|found| !found.is_empty()) {
                parts.push((spelling::bytes_of(found), stand_in));
            }
        };
        for (at, letter) in letters.iter().enumerate() {
            match letter.is {
                '/' | '\\' => {
                    if let Some((from, to)) = self
                        .homes
                        .iter()
                        .find_map(|home| home_at(letters, at, home))
                    {
                        put(from, to, HOME);
                    }
                }
                ':' => {
                    if let Some((from, to)) = address_around(letters, at) {
                        put(from, to, ADDRESS);
                    }
                }
                '@' if !self.names.is_empty() || !self.homes.is_empty() => {
                    if let Some((from, to)) = email_around(letters, at) {
                        put(from, to, EMAIL);
                    }
                }
                _ => {}
            }
            // An escape can begin a name right behind another word: `Users\\u005a...`.
            if at > 0 && is_word(letters, at - 1) && !letter.is_escaped() {
                continue;
            }
            for (name, stand_in) in &self.names {
                if let Some(to) = name.at(letters, at).filter(|&to| !is_word(letters, to)) {
                    put(at, to, stand_in);
                }
            }
            for source in &self.sources {
                if let Some(to) = word_at(letters, at, source).filter(|&to| !is_word(letters, to)) {
                    put(at, to, ADDRESS);
                }
            }
        }
    }
}

/// Puts one mark where lines were left out.
fn put_mark(out: &mut String, left_out: &mut usize) {
    match std::mem::take(left_out) {
        0 => {}
        1 => out.push_str("[1 line left out: it may hold a password, a key or a name]\n"),
        lines => writeln!(
            out,
            "[{lines} lines left out: they may hold a password, a key or a name]"
        )
        .expect("a string takes every text"),
    }
}

/// Names to look for, each once.
#[derive(Default)]
struct Names(Vec<(Name, &'static str)>);

impl Names {
    /// Adds `name`, and each word of one with spaces: a path cut at a space ends in its first.
    fn add(&mut self, name: &str, stand_in: &'static str) {
        let words = name.split_whitespace().filter(|word| word.len() > 2);
        for name in std::iter::once(name.trim()).chain(words) {
            let name = Name::new(name);
            if !name.whole.is_empty() && self.0.iter().all(|(other, _)| *other != name) {
                self.0.push((name, stand_in));
            }
        }
    }
}

impl Name {
    fn new(name: &str) -> Self {
        let whole: Vec<char> = name.nfc().map(small).collect();
        let apart = name.nfd().map(small).collect();
        let short = whole
            .iter()
            .copied()
            .filter(|letter| !matches!(letter, ' ' | '.'))
            .take(6)
            .collect();
        Self {
            whole,
            apart,
            short,
        }
    }

    /// Where this name ends in `letters` when it stands at `at`, whole or in its short form.
    fn at(&self, letters: &[Letter], at: usize) -> Option<usize> {
        if let Some(tilde) = word_at(letters, at, &self.short)
            && letters.get(tilde).is_some_and(|letter| letter.is == '~')
        {
            let end = end_of(letters, tilde + 1, |is| !is.is_ascii_digit());
            if end > tilde + 1 {
                return Some(end);
            }
        }
        word_at(letters, at, &self.whole)
            .or_else(|| word_at(letters, at, &self.apart))
            .filter(|&end| !is_word(letters, end))
    }
}

/// The names of the folders down to `path`, on either system: a report made on one can hold the
/// other's paths, as Wine writes them.
fn folders(path: &Path) -> Vec<String> {
    let path = path.to_string_lossy();
    let path = path.strip_prefix(r"\\?\UNC").unwrap_or(&path);
    let names = path.split(['/', '\\']);
    names
        .filter(|name| !matches!(*name, "" | "." | "?") && !name.ends_with(':'))
        .map(str::to_owned)
        .collect()
}

/// The server, the host and the repository of each source, in small letters.
fn words_of<'a>(sources: impl IntoIterator<Item = &'a str>) -> Vec<Vec<char>> {
    let mut words: Vec<Vec<char>> = Vec::new();
    for source in sources {
        let address = source
            .split_once("://")
            .map_or(source, |(_, address)| address);
        let (server, path) = address.split_once('/').unwrap_or((address, ""));
        let host = server.split_once(':').map_or(server, |(host, _)| host);
        let mut names = path.split('/').filter(|name| !name.is_empty());
        let repository = names
            .next()
            .zip(names.next())
            .map(|(owner, name)| format!("{owner}/{name}"));
        for word in repository.as_deref().into_iter().chain([server, host]) {
            let word: Vec<char> = word.chars().map(small).collect();
            if !word.is_empty() && !words.contains(&word) {
                words.push(word);
            }
        }
    }
    words
}

/// The home folder whose first slash stands at `at`: each folder after one or more slashes of
/// either kind, with the drive letter in front of it and Windows' `\\?\` or `\\?\UNC` before that.
fn home_at(letters: &[Letter], at: usize, home: &[Name]) -> Option<(usize, usize)> {
    let is = |index: usize| letters.get(index).map(|letter| letter.is);
    let from = if at >= 2
        && is(at - 1) == Some(':')
        && is(at - 2).is_some_and(|drive| drive.is_ascii_alphabetic())
        && !(at >= 3 && is_word(letters, at - 3))
    {
        verbatim_before(letters, at - 2).unwrap_or(at - 2)
    } else if let Some(from) = at
        .checked_sub(3)
        .filter(|&server| word_at(letters, server, &['u', 'n', 'c']).is_some())
        .and_then(|server| verbatim_before(letters, server))
    {
        from
    } else if at >= 1 && (is_word(letters, at - 1) || is_slash(letters, at - 1)) {
        return None;
    } else {
        at
    };
    let mut to = at;
    for name in home {
        let folder = (to..).find(|&next| !is_slash(letters, next))?;
        if folder == to {
            return None;
        }
        to = name.at(letters, folder)?;
    }
    Some((from, to))
}

/// Where the `\\?\` begins that ends in front of `at`: Windows takes the path behind it as it is
/// written.
fn verbatim_before(letters: &[Letter], at: usize) -> Option<usize> {
    let slashes_before = |at: usize| {
        let before = letters.get(..at).unwrap_or_default();
        let slashes = before.iter().rev();
        slashes
            .take_while(|letter| matches!(letter.is, '/' | '\\'))
            .count()
    };
    let behind = slashes_before(at);
    let mark = at.checked_sub(behind + 1).filter(|_| behind > 0)?;
    let is_mark = letters.get(mark).is_some_and(|letter| letter.is == '?');
    let before = slashes_before(mark);
    (is_mark && before > 1).then_some(mark - before)
}

/// The web address of any scheme whose colon stands at `at`, to its end: it can hold brackets,
/// commas and semicolons, and what is cut off too early can be the secret in it.
fn address_around(letters: &[Letter], at: usize) -> Option<(usize, usize)> {
    if !(is_slash(letters, at + 1) && is_slash(letters, at + 2)) {
        return None;
    }
    let is_scheme = |letter: &&Letter| {
        letter.is.is_ascii_alphanumeric() || matches!(letter.is, '+' | '-' | '.')
    };
    let scheme = letters[..at].iter().rev().take_while(is_scheme).count();
    // One letter is a drive.
    if scheme < 2 {
        return None;
    }
    let to = end_of(letters, at + 3, |is| {
        is.is_whitespace() || matches!(is, '"' | '\'' | '<' | '>' | '`')
    });
    let to = without_end(letters, to, ".,;:!)]}\\");
    (to > at + 3).then_some((at - scheme, to))
}

/// The email address whose `@` stands at `at`, with a path behind its host, as in
/// `git@forge.example:owner/name`.
fn email_around(letters: &[Letter], at: usize) -> Option<(usize, usize)> {
    let outside = |is: char| is.is_whitespace() || "\"'<>()[]{},;|`".contains(is);
    let local = letters[..at]
        .iter()
        .rev()
        .take_while(|letter| !outside(letter.is) && !"=:/\\@".contains(letter.is))
        .count();
    let to = without_end(letters, end_of(letters, at + 1, outside), ".:!?\\");
    let host: String = letters
        .get(at + 1..to)?
        .iter()
        .map(|letter| letter.is)
        .take_while(|is| !":/?#\\".contains(*is))
        .collect();
    let (name, last) = host.rsplit_once('.')?;
    let numbered = host.split('.').count() == 4 && host.split('.').all(|n| n.parse::<u8>().is_ok());
    let is_host = !name.is_empty()
        && !name.starts_with('.')
        && (last.starts_with(char::is_alphabetic) || numbered);
    (local > 0 && is_host).then_some((at - local, to))
}

/// Where the first letter from `at` on that `ends` stands, or the end.
fn end_of(letters: &[Letter], at: usize, ends: impl Fn(char) -> bool) -> usize {
    let rest = letters.get(at..).unwrap_or_default();
    at + rest.iter().take_while(|letter| !ends(letter.is)).count()
}

/// `end` moved in front of the letters of `after` that stand there.
fn without_end(letters: &[Letter], end: usize, after: &str) -> usize {
    let kept = letters.get(..end).unwrap_or_default();
    kept.iter()
        .rposition(|letter| !after.contains(letter.is))
        .map_or(0, |last| last + 1)
}

/// Where `word`, in small letters, ends in `letters` when it stands at `at`.
fn word_at(letters: &[Letter], at: usize, word: &[char]) -> Option<usize> {
    let found = letters.get(at..at.checked_add(word.len())?)?;
    let same = !word.is_empty()
        && found
            .iter()
            .zip(word)
            .all(|(letter, wanted)| small(letter.is) == *wanted);
    same.then_some(at + word.len())
}

/// Whether the letter at `at` goes on a name: `_` does not, as in `zebra_saves`.
fn is_word(letters: &[Letter], at: usize) -> bool {
    letters
        .get(at)
        .is_some_and(|letter| letter.is.is_alphanumeric())
}

fn is_slash(letters: &[Letter], at: usize) -> bool {
    letters
        .get(at)
        .is_some_and(|letter| matches!(letter.is, '/' | '\\'))
}

fn small(letter: char) -> char {
    if letter.is_ascii() {
        letter.to_ascii_lowercase()
    } else {
        letter.to_lowercase().next().unwrap_or(letter)
    }
}
