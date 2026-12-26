//! A text without the person's names: their home folder, the folders they chose, their user name
//! and computer name in every spelling, their accounts' and network cards' numbers, email
//! addresses, web addresses, and the sources they added.

use std::cmp::Reverse;
use std::fmt::Write as _;
use std::ops::Range;
use std::path::Path;

use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;

use super::credentials::Credentials;
use super::report::Person;
use super::spelling::{self, JOINT, Letter};
use crate::engine::state;

const HOME: &str = "~";
const FOLDER: &str = "<folder>";
const USER: &str = "<user>";
const HOST: &str = "<host>";
const ACCOUNT: &str = "<id>";
const CARD: &str = "<mac>";
const ADDRESS: &str = "<address>";
const EMAIL: &str = "<email>";

/// The folders homes lie in: a home that ends in one of these is not named after its person.
const SHARED_FOLDERS: [&str; 2] = ["home", "users"];
/// The folders behind which a path begins again at the system's root: Wine's `\\?\unix`, Linux's
/// `/proc/self/root` and Steam's `/run/host`.
const ROOTS: [[char; 4]; 3] = [
    ['u', 'n', 'i', 'x'],
    ['r', 'o', 'o', 't'],
    ['h', 'o', 's', 't'],
];
/// Windows cuts a computer's name to this many letters for its old programs.
const CUT_HOST: usize = 15;
/// The most letters of an email address or a login before its host.
const LONGEST_LOGIN: usize = 320;

/// What a report leaves out.
#[derive(Debug, Default)]
pub(super) struct Filter {
    /// The home folder and then the folders the person chose, each as the system names it and as
    /// its links resolve, name by name, and what stands in their place.
    folders: Vec<(Vec<Name>, &'static str)>,
    names: Vec<(Name, &'static str)>,
    /// The computer's name as Windows cuts it, or as it was before when it comes cut already:
    /// letters that go on belong to it.
    cut_host: Option<Name>,
    /// The hosts and repositories of the sources the person added.
    sources: Vec<Vec<char>>,
    /// A name holds a letter beyond ASCII, which a broken text can show in part.
    beyond_ascii: bool,
}

/// A name in the spellings and the short forms programs write it in, all in small letters.
#[derive(Debug, PartialEq, Eq)]
struct Name {
    /// As the system writes it, first; with each accent as a letter of its own, as macOS and some
    /// drives write file names; without accents; and with a question mark for each letter that an
    /// old program had none for.
    spellings: Vec<Vec<char>>,
    /// Windows writes `Jane Doe` as `JANEDO~1`, and `jane.smithson` as `JANE~1.SMI`, where a
    /// program asks for short paths: what stands before the `~`.
    stems: Vec<Vec<char>>,
    /// The same as Wine writes it, up to the three letters it makes of the whole name.
    stem_of_wine: Vec<char>,
    /// The first letters behind the last dot, which every short form keeps.
    extension: Vec<char>,
}

/// A part of a text to replace, and what stands there instead.
type Part = (Range<usize>, &'static str);

impl Filter {
    pub(super) fn new<'a>(person: &Person, sources: impl IntoIterator<Item = &'a str>) -> Self {
        let mut folders: Vec<(Vec<Name>, &'static str)> = Vec::new();
        let mut names = Names::default();
        names.add(&person.host, HOST);
        let machine = person
            .host
            .split_once('.')
            .map_or(&*person.host, |(machine, _)| machine);
        names.add(machine, HOST);
        names.add(&person.user, USER);
        let chosen = person.folders.iter().map(|folder| (folder, FOLDER));
        for (folder, stand_in) in std::iter::once((&person.home, HOME)).chain(chosen) {
            // Programs write a folder behind a link either way.
            for path in [folder.clone(), state::resolve(folder)] {
                let folder = folders_of(&path);
                if stand_in == HOME
                    && let Some(last) = folder.last()
                    && !SHARED_FOLDERS
                        .iter()
                        .any(|shared| last.eq_ignore_ascii_case(shared))
                {
                    names.add(last, USER);
                }
                let folder: Vec<Name> = folder.iter().map(|name| Name::new(name)).collect();
                if !folder.is_empty() && folders.iter().all(|(known, _)| *known != folder) {
                    folders.push((folder, stand_in));
                }
            }
        }
        let beyond_ascii = folders
            .iter()
            .flat_map(|(folder, _)| folder)
            .chain(names.0.iter().map(|(name, _)| name))
            .any(Name::is_beyond_ascii);
        Self {
            folders,
            names: names.0,
            cut_host: cut_name(machine),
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
                .then(|| self.shown(line))
                .filter(|(line, with_names)| {
                    !credentials.take(line, with_names.as_deref().unwrap_or(line))
                });
            if let Some((line, _)) = kept {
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
        replaced(text, self.parts(text))
    }

    /// A log's `line` as a report shows it, and the same with the user's and the computer's name
    /// still in it where it holds one.
    fn shown(&self, line: &str) -> (String, Option<String>) {
        // The names go before the colours do, which tell one word from the next.
        let without = |parts| {
            let line = spelling::shown(&replaced(line, parts)).replace(JOINT, "");
            line.trim_end().to_owned()
        };
        let parts = self.parts(line);
        let is_name = |(_, stand_in): &Part| matches!(*stand_in, USER | HOST);
        let with_names = parts.iter().any(is_name).then(|| {
            let others = parts.iter().filter(|part| !is_name(part));
            without(others.cloned().collect())
        });
        (without(parts), with_names)
    }

    fn parts(&self, text: &str) -> Vec<Part> {
        let mut parts = Vec::new();
        for letters in spelling::readings(text) {
            self.find(&letters, &mut parts);
        }
        parts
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
        let knows_person = !self.names.is_empty() || !self.folders.is_empty();
        // Where the last address ends, with the marks behind it, and the last cut name with what it
        // goes on with. What begins in one ends there too: to look for that end again for each
        // would take the square of the line's length.
        let mut address_end = 0;
        let mut host_end = 0;
        for (at, letter) in letters.iter().enumerate() {
            match letter.is {
                '/' | '\\' => {
                    let folder = self.folders.iter().find_map(|(folder, stand_in)| {
                        folder_at(letters, at, folder).map(|found| (found, *stand_in))
                    });
                    if let Some(((from, to), stand_in)) = folder {
                        put(from, to, stand_in);
                    }
                    if knows_person && let Some((from, to)) = account_behind(letters, at) {
                        put(from, to, ACCOUNT);
                    }
                }
                ':' if at >= address_end => {
                    if let Some(from) = scheme_before(letters, at) {
                        let begins = at + 3;
                        let (to, end) = address_at(letters, begins);
                        if to > begins {
                            put(from, to, ADDRESS);
                        }
                        address_end = end;
                    }
                }
                '@' if knows_person && at >= address_end => {
                    if let Some((from, to)) = login_around(letters, at) {
                        put(from, to, ADDRESS);
                        address_end = to;
                    } else if let Some((from, to)) = email_around(letters, at) {
                        put(from, to, EMAIL);
                        address_end = to;
                    }
                }
                _ => {}
            }
            if !begins_word(letters, at) {
                continue;
            }
            if knows_person {
                if let Some((from, to)) = account_at(letters, at) {
                    put(from, to, ACCOUNT);
                }
                if let Some(to) = card_at(letters, at) {
                    put(at, to, CARD);
                }
            }
            if let Some(host) = &self.cut_host
                && let Some(to) = host.cut_at(letters, at, host_end)
            {
                put(at, to, HOST);
                host_end = to;
            }
            for (name, stand_in) in &self.names {
                if let Some(to) = name.at(letters, at) {
                    put(at, to, stand_in);
                }
            }
            for source in &self.sources {
                if let Some(to) = word_at(letters, at, source).filter(|&to| ends_word(letters, to))
                {
                    put(at, to, ADDRESS);
                }
            }
        }
    }
}

/// `text` with its `parts` replaced; of parts that overlap, all goes and the longest one's stand-in
/// stays.
fn replaced(text: &str, mut parts: Vec<Part>) -> String {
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
            self.add_one(Name::new(name), stand_in);
        }
    }

    fn add_one(&mut self, name: Name, stand_in: &'static str) {
        if !name.spellings.is_empty() && self.0.iter().all(|(other, _)| *other != name) {
            self.0.push((name, stand_in));
        }
    }
}

impl Name {
    fn new(name: &str) -> Self {
        let whole: Vec<char> = name.nfc().map(small).collect();
        let marked: Vec<char> = whole
            .iter()
            .map(|&letter| if letter.is_ascii() { letter } else { '?' })
            .collect();
        let left = marked
            .iter()
            .filter(|letter| letter.is_ascii_alphanumeric());
        // Less than three letters are no name any more.
        let marked = if left.count() > 2 { marked } else { Vec::new() };
        let plain = name.nfd().filter(|&letter| !is_combining_mark(letter));
        let spellings = [
            whole.clone(),
            name.nfd().map(small).collect(),
            plain.map(small).flat_map(without_stroke).collect(),
            marked,
        ];
        let start = whole.iter().take_while(|&&letter| letter == '.').count();
        let dot = whole.iter().rposition(|&letter| letter == '.');
        let (base, extension) = match dot.filter(|&dot| dot > start) {
            Some(dot) => (&whole[..dot], &whole[dot + 1..]),
            None => (&*whole, &[][..]),
        };
        let letters_of = |name: &[char]| -> Vec<char> {
            let letters = name.iter().filter(|letter| !matches!(letter, ' ' | '.'));
            letters.copied().collect()
        };
        let stems = [base, &*whole].map(|name| {
            let mut stem = letters_of(name);
            stem.truncate(6);
            stem
        });
        let without_dots = base.iter().filter(|&&letter| letter != '.');
        let mut stem_of_wine: Vec<char> = without_dots
            .take(4)
            .map(|&letter| {
                let is_kept = letter.is_ascii() && !"*?<>|\"+=,;[] ~".contains(letter);
                if is_kept { letter } else { '_' }
            })
            .collect();
        if !stem_of_wine.is_empty() {
            stem_of_wine.resize(5, '~');
        }
        Self {
            spellings: distinct(spellings),
            stems: distinct(stems),
            stem_of_wine,
            extension: extension.iter().copied().take(3).collect(),
        }
    }

    fn is_beyond_ascii(&self) -> bool {
        self.spellings
            .first()
            .is_some_and(|whole| !whole.iter().all(char::is_ascii))
    }

    /// Where this name ends in `letters` when it stands at `at`, in one of its spellings or short
    /// forms, and no word goes on behind it.
    fn at(&self, letters: &[Letter], at: usize) -> Option<usize> {
        if let Some(end) = self.short_at(letters, at) {
            return Some(end);
        }
        self.spelled_at(letters, at)
            .find(|&end| ends_word(letters, end))
    }

    /// Where each spelling of this name ends that stands at `at`, whatever stands behind it.
    fn spelled_at(&self, letters: &[Letter], at: usize) -> impl Iterator<Item = usize> {
        self.spellings
            .iter()
            .filter_map(move |spelling| word_at(letters, at, spelling))
    }

    /// As [`Self::at`], for a cut name: to the end of the letters and lines it goes on with. That is
    /// `last_end`, the end of the last cut name, for one that stands in it.
    fn cut_at(&self, letters: &[Letter], at: usize, last_end: usize) -> Option<usize> {
        let end = self.spelled_at(letters, at).next()?;
        if end <= last_end {
            return Some(last_end);
        }
        Some(end_of(letters, end, |is| {
            !(is.is_alphanumeric() || is == '-')
        }))
    }

    /// As [`Self::at`], for the short forms: `JANEDO~1`, `JANE~1.SMI`, `JA3F2C~1.SMI`, which
    /// Windows writes once four names have the same letters, and Wine's `JANE~B2C.SMI`.
    fn short_at(&self, letters: &[Letter], at: usize) -> Option<usize> {
        let numbered = |tilde: usize| {
            letters.get(tilde).filter(|letter| letter.is == '~')?;
            let end = end_of(letters, tilde + 1, |is| !is.is_ascii_digit());
            (end > tilde + 1).then_some(end)
        };
        let all = |from: usize, count: usize, is: fn(&char) -> bool| {
            let found = letters.get(from..from + count)?;
            found
                .iter()
                .all(|letter| is(&letter.is))
                .then_some(from + count)
        };
        let of_windows = self.stems.iter().find_map(|stem| {
            let plain = word_at(letters, at, stem).and_then(numbered);
            plain.or_else(|| {
                let hash = word_at(letters, at, stem.get(..2)?)?;
                numbered(all(hash, 4, char::is_ascii_hexdigit)?)
            })
        });
        let end = of_windows.or_else(|| {
            let hash = word_at(letters, at, &self.stem_of_wine)?;
            all(hash, 3, char::is_ascii_alphanumeric)
        })?;
        let extension = letters
            .get(end)
            .filter(|letter| letter.is == '.')
            .and_then(|_| word_at(letters, end + 1, &self.extension));
        [extension, Some(end)]
            .into_iter()
            .flatten()
            .find(|&end| ends_word(letters, end))
    }
}

/// The computer's name `host` as Windows cuts it, where it is long enough for that.
fn cut_name(host: &str) -> Option<Name> {
    let cut: String = host.chars().take(CUT_HOST).collect();
    (cut.chars().count() == CUT_HOST).then(|| Name::new(&cut))
}

/// `words` without the empty ones, each once.
fn distinct(words: impl IntoIterator<Item = Vec<char>>) -> Vec<Vec<char>> {
    let mut kept: Vec<Vec<char>> = Vec::new();
    for word in words {
        if !word.is_empty() && !kept.contains(&word) {
            kept.push(word);
        }
    }
    kept
}

/// The plain letters a program puts in the place of one that is no plain letter with an accent.
fn without_stroke(letter: char) -> impl Iterator<Item = char> {
    let plain = match letter {
        'ł' => "l",
        'ø' => "o",
        'đ' | 'ð' => "d",
        'ħ' => "h",
        'ı' => "i",
        'ŧ' => "t",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'þ' => "th",
        _ => "",
    };
    let same = plain.is_empty().then_some(letter);
    plain.chars().chain(same)
}

/// The names of the folders down to `path`, on either system: a report made on one can hold the
/// other's paths, as Wine writes them.
fn folders_of(path: &Path) -> Vec<String> {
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

/// The `folder` whose first slash stands at `at`: each name after one or more slashes of either
/// kind, with the drive letter in front of it and Windows' `\\?\` or `\\?\UNC` before that. Behind
/// a drive letter the path can begin at any folder further down: a drive of Wine's can be any
/// folder, and the person can choose another before the report is made.
fn folder_at(letters: &[Letter], at: usize, folder: &[Name]) -> Option<(usize, usize)> {
    let is = |index: usize| letters.get(index).map(|letter| letter.is);
    let mut beginnings = 1;
    let from = if at >= 2
        && is(at - 1) == Some(':')
        && is(at - 2).is_some_and(|drive| drive.is_ascii_alphabetic())
        && !(at >= 3 && is_word(letters, at - 3))
    {
        beginnings = folder.len();
        verbatim_before(letters, at - 2).unwrap_or(at - 2)
    } else if let Some(from) = at
        .checked_sub(3)
        .filter(|&server| word_at(letters, server, &['u', 'n', 'c']).is_some())
        .and_then(|server| verbatim_before(letters, server))
    {
        from
    } else if let Some(root) = at.checked_sub(4).filter(|&root| {
        begins_word(letters, root)
            && ROOTS
                .iter()
                .any(|name| word_at(letters, root, name).is_some())
    }) {
        verbatim_before(letters, root).unwrap_or(at)
    } else if at >= 1 && (is_word(letters, at - 1) || is_slash(letters, at - 1)) {
        return None;
    } else {
        at
    };
    (0..beginnings)
        .filter_map(|beginning| folder.get(beginning..))
        .find_map(|folder| end_of_folder(letters, at, folder))
        .map(|to| (from, to))
}

/// Where the last name of `folder` ends, when its first slash stands at `at`.
fn end_of_folder(letters: &[Letter], at: usize, folder: &[Name]) -> Option<usize> {
    folder.iter().try_fold(at, |at, name| {
        let begins = end_of(letters, at, |is| !matches!(is, '/' | '\\'));
        name.at(letters, begins).filter(|_| begins > at)
    })
}

/// Where the `\\?\` or `\\.\` begins that ends in front of `at`: Windows takes the path behind it
/// as it is written.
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
    let is_mark = letters
        .get(mark)
        .is_some_and(|letter| matches!(letter.is, '?' | '.'));
    let before = slashes_before(mark);
    (is_mark && before > 1).then_some(mark - before)
}

/// The number of a Steam account behind the slash at `at`, as in `userdata/1234567`.
fn account_behind(letters: &[Letter], at: usize) -> Option<(usize, usize)> {
    const FOLDER: [char; 8] = ['u', 's', 'e', 'r', 'd', 'a', 't', 'a'];
    let folder = at.checked_sub(FOLDER.len())?;
    word_at(letters, folder, &FOLDER).filter(|_| begins_word(letters, folder))?;
    let from = end_of(letters, at, |is| !matches!(is, '/' | '\\'));
    number_at(letters, from).map(|to| (from, to))
}

/// The number of the Steam account that `U:1:1234567` at `at` names.
fn account_at(letters: &[Letter], at: usize) -> Option<(usize, usize)> {
    let universe = word_at(letters, at, &['u', ':'])?;
    let colon = number_at(letters, universe)?;
    let from = word_at(letters, colon, &[':'])?;
    number_at(letters, from).map(|to| (from, to))
}

/// Where the number ends that stands at `at`.
fn number_at(letters: &[Letter], at: usize) -> Option<usize> {
    let to = end_of(letters, at, |is| !is.is_ascii_digit());
    (to > at && ends_word(letters, to)).then_some(to)
}

/// Where the address of a network card ends that stands at `at`, as `a1:b2:c3:d4:e5:f6` or with
/// lines in place of the colons: six pairs, no fewer and no more.
fn card_at(letters: &[Letter], at: usize) -> Option<usize> {
    const PAIRS: usize = 6;
    let is = |index: usize| letters.get(index).map(|letter| letter.is);
    let is_pair = |at: usize| {
        [at, at + 1].map(|at| is(at).is_some_and(|is| is.is_ascii_hexdigit())) == [true; 2]
    };
    let mark = is(at + 2).filter(|mark| matches!(mark, ':' | '-'))?;
    let to = at + 3 * PAIRS - 1;
    let is_card = (0..PAIRS).all(|pair| {
        let at = at + 3 * pair;
        is_pair(at) && (pair == PAIRS - 1 || is(at + 2) == Some(mark))
    });
    let goes_on = is(to) == Some(mark) && is_pair(to + 1);
    let began_before = at
        .checked_sub(3)
        .is_some_and(|before| is(before + 2) == Some(mark) && is_pair(before));
    (is_card && !goes_on && !began_before && ends_word(letters, to)).then_some(to)
}

/// Where a web address of any scheme begins whose colon stands at `at`, two slashes behind it.
fn scheme_before(letters: &[Letter], at: usize) -> Option<usize> {
    if !(is_slash(letters, at + 1) && is_slash(letters, at + 2)) {
        return None;
    }
    let is_scheme = |letter: &&Letter| {
        letter.is.is_ascii_alphanumeric() || matches!(letter.is, '+' | '-' | '.')
    };
    let scheme = letters[..at].iter().rev().take_while(is_scheme).count();
    // One letter is a drive.
    (scheme >= 2).then_some(at - scheme)
}

/// Where the web address ends whose host stands at `at`, and where the marks end that a sentence
/// puts behind it: an address can hold brackets, commas and semicolons, and what is cut off too
/// early can be the secret in it.
fn address_at(letters: &[Letter], at: usize) -> (usize, usize) {
    let end = end_of(letters, at, |is| {
        is.is_whitespace() || matches!(is, '"' | '\'' | '<' | '>' | '`')
    });
    (without_end(letters, end, ".,;:!)]}\\"), end)
}

/// The email address whose `@` stands at `at`, with a path behind its host, as in
/// `git@forge.example:owner/name`.
fn email_around(letters: &[Letter], at: usize) -> Option<(usize, usize)> {
    let host = host_behind(letters, at);
    let (name, last) = host.rsplit_once('.')?;
    let is_host = !name.is_empty()
        && !name.starts_with('.')
        && (last.starts_with(char::is_alphabetic) || is_numbered(&host));
    if !is_host {
        return None;
    }
    let local = letters[..at]
        .iter()
        .rev()
        .take(LONGEST_LOGIN)
        .take_while(|letter| !parts_addresses(letter.is) && !"=:/\\".contains(letter.is))
        .count();
    if local == 0 {
        return None;
    }
    let to = without_end(letters, end_of(letters, at + 1, parts_addresses), ".:!?\\");
    Some((at - local, to))
}

/// The login whose `@` stands at `at`, with its host: `jane:hunter2@localhost:3128`.
fn login_around(letters: &[Letter], at: usize) -> Option<(usize, usize)> {
    let host = host_behind(letters, at);
    let is_version = host
        .strip_prefix('v')
        .is_some_and(|rest| rest.starts_with(|is: char| is.is_ascii_digit()));
    let is_host = host.starts_with(char::is_alphabetic) && !is_version;
    if !(is_host || is_numbered(&host)) {
        return None;
    }
    let length = letters[..at]
        .iter()
        .rev()
        .take(LONGEST_LOGIN)
        .take_while(|letter| !(letter.is.is_whitespace() || "\"'<>()`".contains(letter.is)))
        .count();
    let login = &letters[at - length..at];
    let colon = login.iter().position(|letter| letter.is == ':')?;
    // `C:\x@2` is a path and `a::b@c` a name in a program.
    let secret = login.get(colon + 1)?.is;
    if matches!(secret, '/' | '\\' | ':') {
        return None;
    }
    let user = login[..colon].iter().rev();
    let user = user
        .take_while(|letter| !"=/\\,;|[]{}".contains(letter.is))
        .count();
    if user == 0 {
        return None;
    }
    let to = without_end(letters, end_of(letters, at + 1, parts_addresses), ".:!?\\");
    Some((at - length + colon - user, to))
}

/// What stands for a host behind the `@` at `at`.
fn host_behind(letters: &[Letter], at: usize) -> String {
    letters
        .get(at + 1..)
        .unwrap_or_default()
        .iter()
        .map(|letter| letter.is)
        .take_while(|&is| !parts_addresses(is) && !":/?#\\@".contains(is))
        .collect::<String>()
        .trim_end_matches(['.', '!'])
        .to_owned()
}

/// Whether `host` is an address of four numbers.
fn is_numbered(host: &str) -> bool {
    host.split('.').count() == 4 && host.split('.').all(|number| number.parse::<u8>().is_ok())
}

/// Whether an email address or a login ends in front of `is`.
fn parts_addresses(is: char) -> bool {
    is.is_whitespace() || "\"'<>()[]{},;|`".contains(is)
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

/// Whether a name can begin at `at`. An escape can begin one right behind another word, as in
/// `Users\\u005a...`, and so can another colour.
fn begins_word(letters: &[Letter], at: usize) -> bool {
    let is_marked = |letter: &Letter| letter.is_escaped() || letter.is_apart;
    at == 0 || !is_word(letters, at - 1) || letters.get(at).is_some_and(is_marked)
}

/// Whether no word goes on at `at`.
fn ends_word(letters: &[Letter], at: usize) -> bool {
    !is_word(letters, at) || letters.get(at).is_some_and(|letter| letter.is_apart)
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
