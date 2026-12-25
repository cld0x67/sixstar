//! The ways one text can be read: as it stands, and with the escapes a program wrote it with undone.

use std::ops::Range;

/// How many times over a text is unescaped: JSON inside JSON inside a log's quotes is three.
const TIMES: usize = 4;
const ESCAPE: char = '\u{1b}';

/// One letter of a reading, and the bytes of the text it stands for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Letter {
    pub(super) is: char,
    from: usize,
    to: usize,
}

impl Letter {
    /// Whether the text writes this letter with others.
    pub(super) fn is_escaped(&self) -> bool {
        self.to - self.from > self.is.len_utf8()
    }
}

/// The text as it stands, and then each time its escapes are undone, while there are any: `\u0438`,
/// `\u{438}`, `\xd0\xb8`, `\320\270`, `%D0%B8`, `\/`, `\\`, quotes and line ends. The zeros between
/// the letters of UTF-16 and escaped terminal colours go too.
pub(super) fn readings(text: &str) -> Vec<Vec<Letter>> {
    let as_it_stands = text.char_indices().map(|(at, is)| Letter {
        is,
        from: at,
        to: at + is.len_utf8(),
    });
    let mut readings: Vec<Vec<Letter>> = vec![as_it_stands.collect()];
    while readings.len() <= TIMES
        && let Some(next) = readings.last().and_then(|letters| unescaped(letters))
    {
        readings.push(next);
    }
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

/// What an escape stands for.
enum Meant {
    Letter(char),
    /// One byte of a letter's UTF-8.
    Byte(u8),
}

/// `letters` with every escape undone once; `None` when they hold none.
fn unescaped(letters: &[Letter]) -> Option<Vec<Letter>> {
    if !letters
        .iter()
        .any(|letter| matches!(letter.is, '\\' | '%' | '\0'))
    {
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
    let before = out.len();
    let out = plain(&out);
    (found || out.len() < before).then_some(out)
}

/// Moves the letters that `bytes` spell to `out`. Bytes that are no UTF-8 count as Latin letters of
/// one byte each.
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
            })
        }));
    } else {
        out.extend(bytes.iter().map(|(_, letter)| *letter));
    }
    bytes.clear();
}

/// `letters` without zeros and terminal colours.
fn plain(letters: &[Letter]) -> Vec<Letter> {
    let mut out = Vec::with_capacity(letters.len());
    let mut letters = letters.iter().copied().peekable();
    while let Some(letter) = letters.next() {
        match letter.is {
            '\0' => {}
            ESCAPE => {
                if letters.next_if(|next| next.is == '[').is_some() {
                    for code in letters.by_ref() {
                        if matches!(code.is, '@'..='~') {
                            break;
                        }
                    }
                }
            }
            _ => out.push(letter),
        }
    }
    out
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
            let digits = rest.get(3..)?.iter().take_while(|letter| letter.is != '}');
            let digits = digits.count();
            if !(1..=6).contains(&digits) || at(3 + digits) != Some('}') {
                return None;
            }
            let code = number(rest.get(3..3 + digits)?, 16)?;
            Some((digits + 4, Meant::Letter(char::from_u32(code)?)))
        }
        'u' => {
            let first = number(rest.get(2..6)?, 16)?;
            if let Some(is) = char::from_u32(first) {
                return Some((6, Meant::Letter(is)));
            }
            let second = (at(6) == Some('\\') && at(7) == Some('u'))
                .then(|| number(rest.get(8..12)?, 16))
                .flatten();
            let pair = [first, second.unwrap_or(0)].map(|half| u16::try_from(half).unwrap_or(0));
            match char::decode_utf16(pair).next() {
                Some(Ok(is)) => Some((12, Meant::Letter(is))),
                _ => Some((6, Meant::Letter(char::REPLACEMENT_CHARACTER))),
            }
        }
        '0'..='7' => match rest.get(1..4).and_then(|digits| number(digits, 8)) {
            Some(code) => Some((4, Meant::Byte(byte(code)?))),
            None if at(1) == Some('0') => letter('\0'),
            None => None,
        },
        _ => None,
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
