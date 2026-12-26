//! Which lines of a log look like they carry a password, a token, a key or an account number. Such a
//! line leaves a report whole: what a pattern would leave of it can be the secret.

use super::spelling;

/// How many lines a value that opened a quote, a bracket or a key block takes with it at most, so
/// that one unpaired bracket cannot take the rest of the log.
const LONGEST: usize = 100;
/// The bytes of a word that say whether it can be a secret.
const LONGEST_WORD: usize = 256;

/// A word that holds one of these names a secret wherever it stands.
const SECRETS: [&str; 10] = [
    "password",
    "passwd",
    "passphrase",
    "passcode",
    "apikey",
    "credential",
    "authori",
    "cookie",
    "webhook",
    "privatekey",
];
/// As [`SECRETS`], at the end of a word alone: `csrftoken`, not `tokenizer`.
const SECRET_ENDINGS: [&str; 4] = ["token", "tokens", "secret", "secrets"];
/// As [`SECRETS`], as whole words.
const SECRET_WORDS: [&str; 3] = ["pwd", "bearer", "jwt"];
/// What makes a `key` behind it a secret.
const SECRET_KEYS: [&str; 18] = [
    "api",
    "access",
    "private",
    "secret",
    "client",
    "auth",
    "license",
    "licence",
    "encryption",
    "signing",
    "account",
    "master",
    "ssh",
    "service",
    "subscription",
    "product",
    "serial",
    "activation",
];
/// Words that also mean something harmless: they count with a value behind `=` or `:` alone.
const ACCOUNTS: [&str; 12] = [
    "session",
    "sessionid",
    "sid",
    "account",
    "accountid",
    "login",
    "userid",
    "auth",
    "steamid",
    "onlineid",
    "pass",
    "psk",
];
/// What makes an `id` behind it one of [`ACCOUNTS`].
const ACCOUNT_IDS: [&str; 5] = ["session", "account", "user", "steam", "online"];
/// One of these stands in every key above: a line without them needs no closer look.
const HINTS: [&str; 18] = [
    "pass",
    "pwd",
    "token",
    "secret",
    "key",
    "credential",
    "authori",
    "bearer",
    "cookie",
    "webhook",
    "jwt",
    "session",
    "sid",
    "login",
    "auth",
    "pin",
    "otp",
    "psk",
];
const ID_HINTS: [&str; 4] = ["account", "user", "steam", "online"];
/// Values that keep no secret.
const NO_VALUES: [&str; 11] = [
    "", "true", "false", "none", "null", "nil", "no", "yes", "off", "on", "unknown",
];
/// The beginnings of well-known tokens and keys.
const TOKEN_BEGINNINGS: [&str; 18] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "sk-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "AKIA",
    "ASIA",
    "ya29.",
    "eyJ",
];
/// What a line calls a checksum.
const DIGESTS: [&str; 9] = [
    "sha-", "sha1", "sha2", "md5", "blake", "hash", "digest", "commit", "build",
];
/// What every Steam account number begins with, and how long it is.
const STEAM_ACCOUNT: (&str, usize) = ("7656119", 17);

/// Judges a log's lines in their order: a value can go on in the lines behind its key.
#[derive(Debug, Default)]
pub(super) struct Credentials {
    open: Option<Open>,
}

/// A value that goes on.
#[derive(Debug)]
struct Open {
    until: Until,
    lines: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Until {
    /// The line it began on.
    Here,
    /// The key stood alone: the next text is its value.
    Value,
    Quote(char),
    /// So many brackets are open.
    Brackets(usize),
    /// A key block runs to its end line.
    BlockEnd,
}

impl Credentials {
    /// Whether `line`, the next of its log, leaves the report. `with_names` is the same line before
    /// the person's names went: a user called `steam` takes the key out of `steam_id=`.
    pub(super) fn take(&mut self, line: &str, with_names: &str) -> bool {
        if let Some(open) = self.open.take()
            && open.lines < LONGEST
        {
            self.go_on(goes_on(open.until, with_names), open.lines + 1);
            return true;
        }
        // As it stands alone: an escape undone can join two harmless words into a long one.
        let mut found = has_token(line);
        for letters in spelling::readings(with_names) {
            if let Some(until) = credential(&spelling::text_of(&letters)) {
                found = true;
                self.go_on(until, 0);
            }
        }
        found
    }

    fn go_on(&mut self, until: Until, lines: usize) {
        if until != Until::Here {
            self.open = Some(Open { until, lines });
        }
    }
}

/// Whether `text`, a value alone, looks like a secret.
pub(super) fn is_secret(text: &str) -> bool {
    Credentials::default().take(text, text)
}

/// Where a value ends that goes on into `line` and was to run until `until`.
fn goes_on(until: Until, line: &str) -> Until {
    let ends = match until {
        Until::Here => true,
        Until::Value if line.trim().is_empty() => false,
        Until::Value => {
            return match credential(line) {
                Some(until) if until != Until::Here => until,
                _ => end_of(line.trim()),
            };
        }
        Until::Quote(quote) => line.contains(quote),
        Until::Brackets(open) => return end_of_brackets(open, line),
        Until::BlockEnd => line.contains("-----END"),
    };
    if ends { Until::Here } else { until }
}

/// Where `value` ends, the rest of its line.
fn end_of(value: &str) -> Until {
    match value.trim_start_matches('\\').chars().next() {
        None => Until::Value,
        Some('[' | '{') => end_of_brackets(0, value),
        Some(quote @ ('"' | '\'')) if value.matches(quote).nth(1).is_none() => Until::Quote(quote),
        Some(_) => Until::Here,
    }
}

fn end_of_brackets(open: usize, text: &str) -> Until {
    let mut open = open;
    for letter in text.chars() {
        match letter {
            '[' | '{' => open += 1,
            ']' | '}' => open = open.saturating_sub(1),
            _ => {}
        }
    }
    if open > 0 {
        Until::Brackets(open)
    } else {
        Until::Here
    }
}

/// Where the secret ends that `line` looks like it carries; `None` where it looks like it carries
/// none.
fn credential(line: &str) -> Option<Until> {
    // Once for all its values: each runs to the end of the line.
    let line = line.trim_end();
    if line.contains("-----BEGIN") {
        return Some(goes_on(Until::BlockEnd, line));
    }
    let small = line.to_lowercase();
    if !HINTS
        .iter()
        .chain(&ID_HINTS)
        .any(|hint| small.contains(hint))
    {
        return None;
    }
    // Looked at once: a line can be long and hold thousands of keys.
    let is_digest_shown = names_a_digest(line);
    let last_number = end_of_last_number(line);
    // The last key's value, if one follows it.
    let mut found: Option<Option<&str>> = None;
    let words = words(line);
    for (index, word) in words.iter().enumerate() {
        let before = index
            .checked_sub(1)
            .and_then(|index| words.get(index))
            .filter(|before| before.touches(word, line));
        let behind = &line[word.to..];
        if word.is_secret() || (word.is_key() && before.is_some_and(Word::makes_a_secret_key)) {
            found = Some(value(behind));
        } else if behind.starts_with("::") || line[..word.from].ends_with("::") {
            // The name of a module, as each line of larp's begins with.
        } else if let Some(value) = value(behind)
            && word.names_an_account(before, value)
            && !(word.is_key() && is_hex(first_word(value)) && is_digest_shown)
        {
            found = Some(Some(value));
        } else if word.is_account_id(before) && last_number.is_some_and(|end| end > word.to) {
            found = Some(None);
        }
    }
    found.map(|value| value.map_or(Until::Here, end_of))
}

/// The value behind a key, when a `:` or `=` follows the key and what quotes it. `behind` ends
/// without white space.
fn value(behind: &str) -> Option<&str> {
    let behind = behind.trim_start_matches(|c: char| c.is_whitespace() || "\"'`])>\\".contains(c));
    let value = behind.strip_prefix([':', '='])?;
    Some(value.trim_start_matches(['=', '>', ':']).trim_start())
}

/// Where the last number of `line` ends that an account can have.
fn end_of_last_number(line: &str) -> Option<usize> {
    let mut end = line.len();
    for number in line.rsplit(|c: char| !c.is_ascii_digit()) {
        if number.len() >= 4 {
            return Some(end);
        }
        let before = line.get(..end.checked_sub(number.len())?)?;
        end = before.char_indices().next_back()?.0;
    }
    None
}

/// Whether `value` can be a secret: more than a switch and more than a small count.
fn can_be_secret(value: &str) -> bool {
    let word = first_word(value);
    let is_count = word.len() <= 3 && word.bytes().all(|byte| byte.is_ascii_digit());
    let says_nothing = NO_VALUES.iter().any(|none| word.eq_ignore_ascii_case(none));
    // An empty line behind the key: its value comes on the next one.
    value.is_empty() || !(is_count || says_nothing)
}

/// The first word of `value`, as far as it takes to judge it.
fn first_word(value: &str) -> &str {
    let value = value.trim_start_matches(|c: char| "\"'[{(\\ ".contains(c));
    let value = &value[..value.floor_char_boundary(LONGEST_WORD)];
    let end = value.find(|c: char| c.is_whitespace() || "\"'`,;)]}\\".contains(c));
    &value[..end.unwrap_or(value.len())]
}

fn is_mixed(word: &str) -> bool {
    word.bytes().any(|byte| byte.is_ascii_digit())
        && word.bytes().any(|byte| byte.is_ascii_alphabetic())
}

/// One word of a line in small letters: `accessToken` and `access_token` hold two.
#[derive(Debug)]
struct Word {
    small: String,
    from: usize,
    to: usize,
}

impl Word {
    /// Whether `next` goes on with this word's name: `api key`, `api_key`, `apiKey`.
    fn touches(&self, next: &Self, line: &str) -> bool {
        matches!(&line[self.to..next.from], "" | " " | "_" | "-" | ".")
    }

    fn is_secret(&self) -> bool {
        SECRETS.iter().any(|name| self.small.contains(name))
            || SECRET_ENDINGS.iter().any(|end| self.small.ends_with(end))
            || SECRET_WORDS.contains(&self.small.as_str())
    }

    fn is_key(&self) -> bool {
        matches!(self.small.as_str(), "key" | "keys")
    }

    fn makes_a_secret_key(&self) -> bool {
        SECRET_KEYS.contains(&self.small.as_str())
    }

    /// Whether this word, with the one `before` it, names an account or its secret, and `value` can
    /// be it.
    fn names_an_account(&self, before: Option<&Self>, value: &str) -> bool {
        let small = self.small.as_str();
        if !can_be_secret(value) {
            return false;
        }
        match (small, before) {
            // "shadow pass: 1024 px" is a picture's, "db_pass: k3y" is not.
            ("pass", Some(_)) => is_mixed(first_word(value)),
            ("key", _) => first_word(value).len() >= 6 && is_mixed(first_word(value)),
            ("pin" | "otp", _) => {
                let code = first_word(value);
                code.len() >= 4 && code.bytes().any(|byte| byte.is_ascii_digit())
            }
            ("id", _) => self.is_account_id(before),
            _ => ACCOUNTS.contains(&small),
        }
    }

    fn is_account_id(&self, before: Option<&Self>) -> bool {
        self.small == "id"
            && before.is_some_and(|before| ACCOUNT_IDS.contains(&before.small.as_str()))
    }
}

fn words(line: &str) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut letters = line.char_indices().peekable();
    let mut last: Option<char> = None;
    while let Some((at, letter)) = letters.next() {
        if !letter.is_alphanumeric() {
            last = None;
            continue;
        }
        let next_is_small = letters.peek().is_some_and(|(_, next)| next.is_lowercase());
        // `accessToken` and `APIKey` begin a word at their inner capital.
        let begins = last
            .is_none_or(|last| letter.is_uppercase() && (!last.is_uppercase() || next_is_small));
        let to = at + letter.len_utf8();
        match words.last_mut() {
            Some(word) if !begins => {
                word.small.extend(letter.to_lowercase());
                word.to = to;
            }
            _ => words.push(Word {
                small: letter.to_lowercase().collect(),
                from: at,
                to,
            }),
        }
        last = Some(letter);
    }
    words
}

/// Whether a word of `line` has the shape of a token, whatever stands around it.
fn has_token(line: &str) -> bool {
    let is_digest_shown = names_a_digest(line);
    line.split(|c: char| !(c.is_ascii_alphanumeric() || "_-+/.".contains(c)))
        .any(|word| is_token(word, is_digest_shown))
}

/// Whether `line` says that the long numbers on it are checksums, as larp's lines on the game's
/// file, its build and each shader do: a report needs those.
fn names_a_digest(line: &str) -> bool {
    let line = line.to_lowercase();
    DIGESTS.iter().any(|name| line.contains(name))
}

fn is_hex(word: &str) -> bool {
    word.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_token(word: &str, is_digest_shown: bool) -> bool {
    if TOKEN_BEGINNINGS.iter().any(|begin| {
        word.strip_prefix(begin)
            .is_some_and(|rest| rest.len() >= 8 && is_mixed(word))
    }) {
        return true;
    }
    let pieces: Vec<&str> = word
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|piece| !piece.is_empty())
        .collect();
    let (steam, length) = STEAM_ACCOUNT;
    let is_long_or_account = |piece: &str| {
        (piece.len() >= 20 && is_mixed(piece) && !(is_digest_shown && is_hex(piece)))
            || (piece.len() == length
                && piece.starts_with(steam)
                && piece.bytes().all(|byte| byte.is_ascii_digit()))
    };
    if pieces.iter().any(|piece| is_long_or_account(piece)) {
        return true;
    }
    // The rules below would take the names of folders and versions too.
    if word.contains(['/', '.']) {
        return false;
    }
    let lengths: Vec<usize> = pieces.iter().map(|piece| piece.len()).collect();
    let is_uuid = lengths == [8, 4, 4, 4, 12] && pieces.iter().all(|piece| is_hex(piece));
    // AB12C-DE34F-GH56I-JK78L
    let is_product_key = lengths.len() >= 4
        && lengths.first().is_some_and(|&length| length >= 4)
        && lengths.windows(2).all(|two| two[0] == two[1])
        && !word.contains(|c: char| c == '_' || c == '+' || c.is_ascii_lowercase())
        && is_mixed(word);
    let is_random = word.len() >= 24 && pieces.iter().any(|piece| is_scrambled(piece));
    is_uuid || is_product_key || is_random
}

/// Whether `piece` mixes small letters, capitals and digits as no name does at that length.
fn is_scrambled(piece: &str) -> bool {
    piece.len() >= 10
        && is_mixed(piece)
        && piece.bytes().any(|byte| byte.is_ascii_lowercase())
        && piece.bytes().any(|byte| byte.is_ascii_uppercase())
}
