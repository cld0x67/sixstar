//! The report a person copies after a game, without their user name, host name and home folder.

use std::env;
use std::path::{Component, PathBuf};

use super::{Crash, Ending, Verdict};

const BEST_EFFORT: &str = "SixStar's report of a game. The user name, the host name and the home \
                           folder are taken out where they were found; that is best effort, so read \
                           it before you share it.";
const HOME: &str = "~";
const USER: &str = "<user>";
const HOST: &str = "<host>";
const ADDRESS: &str = "<address>";

/// What ran, as the caller knows it.
#[derive(Debug, Clone, Copy)]
pub struct About<'a> {
    pub larp: &'a str,
    pub proton: &'a str,
    pub card: Option<&'a Card>,
    /// The lists switch and what the start let through, as its report line reads, when the
    /// switch was on: kept apart from the log's last lines, which a long game pushes out.
    pub lists: Option<&'a str>,
}

/// The card the game ran on, as far as the report names it: the card's name, its driver's name
/// and its version. A part that knows the system's cards fills one in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub driver: String,
    pub version: String,
}

#[cfg(any(target_os = "linux", windows))]
impl From<&crate::engine::hardware::Card> for Card {
    fn from(card: &crate::engine::hardware::Card) -> Self {
        Self {
            name: card.name.clone(),
            driver: card.driver.name.clone(),
            version: card.driver.version.clone(),
        }
    }
}

/// The report's text without web addresses, and without the hosts and repositories of `sources`,
/// the addresses the person added, however the log spells them: a private host or a repository of
/// their own names the person as their user name does.
#[must_use]
pub fn without_sources<'a>(text: &str, sources: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = replace(text, ADDRESS, address_at);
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
        for name in repository.as_deref().into_iter().chain([server, host]) {
            if !name.is_empty() {
                text = replace(&text, ADDRESS, |rest| word_at(rest, name));
            }
        }
    }
    text
}

/// The length of the web address at the start of `text`.
fn address_at(text: &str) -> Option<usize> {
    let scheme = ["https://", "http://"]
        .into_iter()
        .find_map(|scheme| starts_with_any_case(text, scheme))?;
    let end = text[scheme..]
        .find(|c: char| c.is_whitespace() || "\"'<>)],;".contains(c))
        .map_or(text.len(), |end| scheme + end);
    Some(end)
}

/// Whose names a report leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub user: String,
    pub host: String,
    pub home: PathBuf,
}

impl Person {
    /// The person this launcher runs for, as far as the system says.
    #[must_use]
    pub fn this() -> Self {
        #[cfg(unix)]
        let (user, host, home) = {
            let user = env::var("USER")
                .or_else(|_| env::var("LOGNAME"))
                .unwrap_or_default();
            let host = rustix::system::uname()
                .nodename()
                .to_string_lossy()
                .into_owned();
            let home = env::var_os("HOME").map_or_default(PathBuf::from);
            (user, host, home)
        };
        #[cfg(windows)]
        let (user, host, home) = {
            let user = env::var("USERNAME").unwrap_or_default();
            let host = env::var("COMPUTERNAME").unwrap_or_default();
            let home = env::var_os("USERPROFILE").map_or_default(PathBuf::from);
            (user, host, home)
        };
        Self { user, host, home }
    }
}

impl Ending {
    /// The versions, the card, the verdict and the last lines, as text to paste into a report.
    /// `watch_stopped` says that the launcher's controller watch stopped a stopped game, not the
    /// person.
    #[must_use]
    pub fn report(&self, about: &About<'_>, person: &Person, watch_stopped: bool) -> String {
        let card = about.card.map_or_else(
            || "unknown".to_owned(),
            |card| format!("{}, driver {} {}", card.name, card.driver, card.version),
        );
        let verdict = match &self.verdict {
            Verdict::Stopped if watch_stopped => "stopped by SixStar's controller watch".to_owned(),
            Verdict::Stopped => "stopped by the person".to_owned(),
            Verdict::Ended => "ended by itself without an error".to_owned(),
            Verdict::Crashed(crash) => crashed(crash),
        };
        let lists = about
            .lists
            .map_or_default(|lists| format!("lists: {lists}\n"));
        let mut text = format!(
            "{BEST_EFFORT}\nlauncher: sixstar {}\nlarp: {}\nProton: {}\ncard: {card}\n{lists}\
             verdict: {verdict}\nthe last lines of the log:\n",
            env!("CARGO_PKG_VERSION"),
            about.larp,
            about.proton,
        );
        for line in &self.last_lines {
            text.push_str(line);
            text.push('\n');
        }
        person.hide(&text)
    }
}

fn crashed(crash: &Crash) -> String {
    let code = crash.code.map_or_else(
        || " without an exit code".to_owned(),
        |code| format!(" with exit code {code} (0x{:08X})", code.cast_unsigned()),
    );
    let known = crash
        .known
        .map_or_default(|known| format!(": {}", known.larp_words()));
    let line = crash
        .line
        .as_ref()
        .map_or_default(|line| format!("\nthe line: {line}"));
    format!("crashed{code}{known}{line}")
}

impl Person {
    /// The text with the home folder in each form a Linux or a Windows program writes it, the host
    /// name and the user name replaced, in any letter case.
    fn hide(&self, text: &str) -> String {
        let home: Vec<String> = self
            .home
            .components()
            .filter_map(|component| match component {
                Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        let mut text = if home.is_empty() {
            text.to_owned()
        } else {
            replace(text, HOME, |rest| home_at(rest, &home))
        };
        for (name, stand_in) in [(&self.host, HOST), (&self.user, USER)] {
            if !name.is_empty() {
                text = replace(&text, stand_in, |rest| word_at(rest, name));
            }
        }
        text
    }
}

/// The text with `stand_in` for each part that `found` measures at its start.
fn replace(text: &str, stand_in: &str, found: impl Fn(&str) -> Option<usize>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut after_word = false;
    while let Some(next) = rest.chars().next() {
        if !after_word && let Some(length) = found(rest) {
            drop_drive(&mut out, stand_in == HOME);
            out.push_str(stand_in);
            rest = &rest[length..];
            after_word = false;
            continue;
        }
        out.push(next);
        after_word = is_word(next);
        rest = &rest[next.len_utf8()..];
    }
    out
}

/// Takes the drive letter of a Windows path off the end of `out` when a home follows it.
fn drop_drive(out: &mut String, home: bool) {
    let mut end = out.chars().rev();
    if home
        && end.next() == Some(':')
        && end
            .next()
            .is_some_and(|letter| letter.is_ascii_alphabetic())
        && !end.next().is_some_and(is_word)
    {
        out.truncate(out.len() - 2);
    }
}

/// The length of the home folder at the start of `text`: each name after one or more slashes or
/// backslashes, and no more of a name after the last.
fn home_at(text: &str, home: &[String]) -> Option<usize> {
    let mut at = 0;
    for name in home {
        let slashes = text[at..]
            .bytes()
            .take_while(|&byte| byte == b'/' || byte == b'\\')
            .count();
        if slashes == 0 {
            return None;
        }
        at += slashes;
        at += starts_with_any_case(&text[at..], name)?;
    }
    (!text[at..].chars().next().is_some_and(is_word)).then_some(at)
}

/// The length of `word` at the start of `text`, when no more of a word follows it.
fn word_at(text: &str, word: &str) -> Option<usize> {
    let length = starts_with_any_case(text, word)?;
    (!text[length..].chars().next().is_some_and(is_word)).then_some(length)
}

/// The length in `text` of `start` at its start, in any letter case.
fn starts_with_any_case(text: &str, start: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    for wanted in start.chars() {
        let (_, found) = chars.next()?;
        if !found.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(at, _)| at))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
