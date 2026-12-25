//! The ways one text can be read: as it stands, and with what a program did to its letters undone.

use std::ops::Range;

/// How many times over a text is unescaped: JSON inside JSON inside a log's quotes is three.
const TIMES: usize = 4;
const ESCAPE: char = '\u{1b}';
const BELL: char = '\u{7}';
/// Stands where a terminal colour stood between two letters: nobody sees it, and it tells one word
/// from the next.
pub(super) const JOINT: char = '\u{200b}';

/// What the bytes 0x80 to 0x9f stand for in Windows' Western code page; `\0` for the five that
/// stand for nothing.
const WESTERN: [char; 32] = [
    '€', '\0', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\0', 'Ž', '\0', '\0', '‘',
    '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\0', 'ž', 'Ÿ',
];

/// One letter of a reading, and the bytes of the text it stands for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Letter {
    pub(super) is: char,
    from: usize,
    to: usize,
    /// A terminal colour stands before it.
    pub(super) is_apart: bool,
}

impl Letter {
    /// Whether the text writes this letter with others.
    pub(super) fn is_escaped(&self) -> bool {
        self.to - self.from > self.is.len_utf8()
    }
}

/// The text as it stands, without what [`plain`] takes out, and then each time its escapes are
/// undone, while there are any: `\u0438`, `\u{438}`, `\xd0\xb8`, `\320\270`, `%D0%B8`, `\/`, `\\`,
/// quotes and line ends. Then the two readings that exclude those: Wine's `\0438`, and UTF-8 that a
/// program took for Windows' Western letters.
pub(super) fn readings(text: &str) -> Vec<Vec<Letter>> {
    let as_it_stands = letters_of(text);
    let of_wine = unescaped(&as_it_stands, escape_of_wine);
    let repaired = repaired(&as_it_stands);
    let mut readings = vec![as_it_stands];
    while readings.len() <= TIMES
        && let Some(next) = readings
            .last()
            .and_then(|letters| unescaped(letters, escape))
    {
        readings.push(next);
    }
    readings.extend(of_wine);
    readings.extend(repaired);
    readings
}

/// The bytes of the text that `letters`, which are not empty, stand for.
pub(super) fn bytes_of(letters: &[Letter]) -> Range<usize> {
    let from = letters.first().map_or(0, |letter| letter.from);
    from..letters.last().map_or(from, |letter| letter.to)
}

pub(super) fn text_of(letters: &[Letter]) -> String {
    letters.iter().map(|letter| letter.is).collect()
}

/// `text` as [`plain`] leaves it, with a [`JOINT`] where a terminal colour alone parted two words.
pub(super) fn shown(text: &str) -> String {
    if !text.contains(|is: char| (is.is_ascii_control() && is != '\t') || is == JOINT) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    for letter in letters_of(text) {
        if letter.is_apart && letter.is.is_alphanumeric() && out.ends_with(char::is_alphanumeric) {
            out.push(JOINT);
        }
        out.push(letter.is);
    }
    out
}

fn letters_of(text: &str) -> Vec<Letter> {
    plain(text.char_indices().map(|(at, is)| Letter {
        is,
        from: at,
        to: at + is.len_utf8(),
        is_apart: false,
    }))
}

/// What an escape stands for.
enum Meant {
    Letter(char),
    /// One byte of a letter's UTF-8.
    Byte(u8),
}

/// `letters` with every escape that `escape` knows undone once; `None` when they hold none.
fn unescaped(
    letters: &[Letter],
    escape: fn(&[Letter]) -> Option<(usize, Meant)>,
) -> Option<Vec<Letter>> {
    if !letters.iter().any(|letter| matches!(letter.is, '\\' | '%')) {
        return None;
    }
    let mut out = Vec::with_capacity(letters.len());
    let mut bytes: Vec<(u8, Letter)> = Vec::new();
    let mut found = false;
    let mut rest = letters;
    while let Some(&first) = rest.first() {
        let (used, meant) = match escape(rest) {
            Some((used, meant)) => {
                found = true;
                (used, meant)
            }
            None => (1, Meant::Letter(first.is)),
        };
        let (taken, after) = rest.split_at(used);
        rest = after;
        let whole = bytes_of(taken);
        let letter = |is| Letter {
            is,
            from: whole.start,
            to: whole.end,
            is_apart: first.is_apart,
        };
        match meant {
            Meant::Byte(byte) => bytes.push((byte, letter(char::from(byte)))),
            Meant::Letter(is) => {
                put_bytes(&mut bytes, &mut out);
                out.push(letter(is));
            }
        }
    }
    put_bytes(&mut bytes, &mut out);
    found.then(|| plain(out.into_iter()))
}

/// `letters` with UTF-8 put together again that a program took for Windows' Western letters, as in
/// `JosÃ©`; `None` when they hold none.
fn repaired(letters: &[Letter]) -> Option<Vec<Letter>> {
    if letters.iter().all(|letter| letter.is.is_ascii()) {
        return None;
    }
    let mut out = Vec::with_capacity(letters.len());
    let mut bytes: Vec<(u8, Letter)> = Vec::new();
    for &letter in letters {
        if let Some(byte) = western_byte(letter.is) {
            bytes.push((byte, letter));
        } else {
            put_bytes(&mut bytes, &mut out);
            out.push(letter);
        }
    }
    put_bytes(&mut bytes, &mut out);
    (out.len() < letters.len()).then_some(out)
}

/// The byte beyond ASCII that stands for `letter` in Windows' Western code page.
fn western_byte(letter: char) -> Option<u8> {
    if letter.is_ascii() {
        return None;
    }
    match WESTERN.iter().position(|&is| is == letter) {
        Some(at) => u8::try_from(0x80 + at).ok(),
        None => byte(u32::from(letter)),
    }
}

/// Moves the letters that `bytes` spell to `out`. Bytes that are no UTF-8 stay one letter each.
fn put_bytes(bytes: &mut Vec<(u8, Letter)>, out: &mut Vec<Letter>) {
    let plain: Vec<u8> = bytes.iter().map(|(byte, _)| *byte).collect();
    if let Ok(text) = std::str::from_utf8(&plain) {
        out.extend(text.char_indices().filter_map(|(at, is)| {
            let (_, first) = bytes.get(at)?;
            let (_, last) = bytes.get(at + is.len_utf8() - 1)?;
            Some(Letter {
                is,
                from: first.from,
                to: last.to,
                is_apart: first.is_apart,
            })
        }));
    } else {
        out.extend(bytes.iter().map(|(_, letter)| *letter));
    }
    bytes.clear();
}

/// `letters` without control codes. What moves a terminal's cursor stands for a space; terminal
/// colours leave the letter behind them marked; the zeros of UTF-16, which stand inside its colours
/// too, go without a trace.
fn plain(letters: impl Iterator<Item = Letter>) -> Vec<Letter> {
    let mut out = Vec::with_capacity(letters.size_hint().0);
    let mut letters = letters.filter(|letter| letter.is != '\0');
    let mut is_apart = false;
    while let Some(letter) = letters.next() {
        let is = match letter.is {
            ESCAPE => {
                skip_escape(&mut letters);
                is_apart = true;
                continue;
            }
            JOINT => {
                is_apart = true;
                continue;
            }
            '\r' | '\u{8}' | '\u{b}' | '\u{c}' => ' ',
            is if is.is_ascii_control() && is != '\t' => continue,
            is => is,
        };
        out.push(Letter {
            is,
            is_apart: is_apart || letter.is_apart,
            ..letter
        });
        is_apart = false;
    }
    out
}

/// Passes over what follows an escape: a control sequence up to its final letter, an operating
/// system command up to its end, or one escape of its intermediates and final letter.
fn skip_escape(letters: &mut impl Iterator<Item = Letter>) {
    match letters.next().map(|letter| letter.is) {
        Some('[') => {
            for letter in letters {
                if matches!(letter.is, '@'..='~') {
                    break;
                }
            }
        }
        Some(']') => {
            let mut is_ending = false;
            for letter in letters {
                if letter.is == BELL || (is_ending && letter.is == '\\') {
                    break;
                }
                is_ending = letter.is == ESCAPE;
            }
        }
        Some(' '..='/') => {
            for letter in letters {
                if !matches!(letter.is, ' '..='/') {
                    break;
                }
            }
        }
        _ => {}
    }
}

/// The escape at the start of `rest`: how many letters it takes and what it stands for.
fn escape(rest: &[Letter]) -> Option<(usize, Meant)> {
    let at = |index: usize| rest.get(index).map(|letter| letter.is);
    if at(0)? == '%' {
        return Some((3, Meant::Byte(byte(number(rest.get(1..3)?, 16)?)?)));
    }
    if at(0)? != '\\' {
        return None;
    }
    let letter = |is| Some((2, Meant::Letter(is)));
    match at(1)? {
        is @ ('/' | '\\' | '"' | '\'') => letter(is),
        'n' | 'r' | 't' | 'b' | 'f' => letter(' '),
        'e' => letter(ESCAPE),
        'x' => Some((4, Meant::Byte(byte(number(rest.get(2..4)?, 16)?)?))),
        'u' if at(2) == Some('{') => {
            // At most six digits.
            let digits = rest.get(3..)?.iter().take(7);
            let digits = digits.take_while(|letter| letter.is != '}').count();
            if !(1..=6).contains(&digits) || at(3 + digits) != Some('}') {
                return None;
            }
            let code = number(rest.get(3..3 + digits)?, 16)?;
            Some((digits + 4, Meant::Letter(char::from_u32(code)?)))
        }
        'u' => wide(rest, 2),
        '0'..='7' => match rest.get(1..4).and_then(|digits| number(digits, 8)) {
            Some(code) => Some((4, Meant::Byte(byte(code)?))),
            None if at(1) == Some('0') => letter('\0'),
            None => None,
        },
        _ => None,
    }
}

/// As [`escape`], in the texts of Wine's debug lines: four digits without a letter before them.
fn escape_of_wine(rest: &[Letter]) -> Option<(usize, Meant)> {
    if rest.first()?.is == '\\'
        && let Some(found) = wide(rest, 1)
    {
        return Some(found);
    }
    escape(rest)
}

/// The escape of one unit of UTF-16, or of the two that write a letter together, whose four digits
/// stand behind `lead` letters.
fn wide(rest: &[Letter], lead: usize) -> Option<(usize, Meant)> {
    let length = lead + 4;
    let first = number(rest.get(lead..length)?, 16)?;
    if let Some(is) = char::from_u32(first) {
        return Some((length, Meant::Letter(is)));
    }
    let second = rest.get(length..2 * length).filter(|second| {
        let is = |letters: &[Letter]| text_of(letters.get(..lead).unwrap_or_default());
        is(second) == is(rest)
    });
    let second = second.and_then(|second| number(second.get(lead..)?, 16));
    let pair = [first, second.unwrap_or(0)].map(|half| u16::try_from(half).unwrap_or(0));
    match char::decode_utf16(pair).next() {
        Some(Ok(is)) => Some((2 * length, Meant::Letter(is))),
        _ => Some((length, Meant::Letter(char::REPLACEMENT_CHARACTER))),
    }
}

fn byte(code: u32) -> Option<u8> {
    u8::try_from(code).ok()
}

/// The number `letters` write in `radix`, all of them digits of it.
fn number(letters: &[Letter], radix: u32) -> Option<u32> {
    letters.iter().try_fold(0_u32, |number, letter| {
        let digit = letter.is.to_digit(radix)?;
        number.checked_mul(radix)?.checked_add(digit)
    })
}
