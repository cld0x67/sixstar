//! The binary VDF layout Steam writes in `shortcuts.vdf`. Parsing finds the byte span of each
//! shortcut and of the fields this part reads; writing replaces only the bytes of our own entry, or
//! only the values of its `Exe`, `StartDir` and `icon` fields, so every other byte stays as it was.

use std::collections::BTreeSet;

const KIND_MAP: u8 = 0x00;
const KIND_STRING: u8 = 0x01;
const KIND_INT32: u8 = 0x02;
const KIND_FLOAT32: u8 = 0x03;
const KIND_POINTER: u8 = 0x04;
const KIND_WIDE: u8 = 0x05;
const KIND_COLOR: u8 = 0x06;
const KIND_UINT64: u8 = 0x07;
const KIND_END: u8 = 0x08;
const KIND_INT64: u8 = 0x0A;
/// The deepest map nesting a shortcuts file may hold; deeper bytes are no shortcuts file of
/// Steam's and cannot exhaust the thread's stack.
const MAX_DEPTH: usize = 64;

/// The root map's opening, `\0shortcuts\0`.
pub(super) const HEADER: &[u8] = b"\x00shortcuts\x00";
/// The name every shortcut SixStar adds carries.
pub(super) const APP_NAME: &str = "SixStar";

/// A shortcut file parsed far enough to find each entry and its fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shortcuts {
    /// The offset of the `shortcuts` map's closing `0x08` inside the top-level map.
    pub(super) root_end: usize,
    pub(super) entries: Vec<Entry>,
}

/// One shortcut map inside the `shortcuts` map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    /// The number, or other key, the shortcuts map holds this entry under.
    pub(super) key: Vec<u8>,
    /// The offset of the entry map's `0x00`, its first byte.
    pub(super) start: usize,
    /// The offset just after the entry map's closing `0x08`.
    pub(super) end: usize,
    pub(super) fields: Vec<Field>,
}

/// One field of an entry map, with the byte span of its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Field {
    pub(super) key: Vec<u8>,
    pub(super) kind: u8,
    /// The offset of the field's value type byte.
    pub(super) start: usize,
    /// The value's first byte and the byte after its last, the string's NUL aside.
    pub(super) value_start: usize,
    pub(super) value_end: usize,
    /// The offset just after the field.
    pub(super) end: usize,
}

/// What an existing entry's three fields should hold, as raw paths without the quotes Steam's `Exe`
/// and `StartDir` values carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Desired<'a> {
    pub(super) exe: &'a str,
    pub(super) start_dir: &'a str,
    pub(super) icon: &'a str,
}

/// Parses a whole `shortcuts.vdf`: the top-level map Steam writes, holding the `shortcuts` map.
/// `None` when the bytes are not the layout Steam writes.
pub(super) fn parse(bytes: &[u8]) -> Option<Shortcuts> {
    let mut pos = 0;
    let mut shortcuts = None;
    loop {
        let kind = *bytes.get(pos)?;
        pos += 1;
        if kind == KIND_END {
            if pos != bytes.len() {
                return None;
            }
            return shortcuts;
        }
        let key_end = find_nul(bytes, pos)?;
        let key = &bytes[pos..key_end];
        pos = key_end + 1;
        if kind == KIND_MAP && key.eq_ignore_ascii_case(b"shortcuts") {
            if shortcuts.is_some() {
                return None;
            }
            let (entries, end) = parse_entries(bytes, pos, 1)?;
            shortcuts = Some(Shortcuts {
                root_end: end - 1,
                entries,
            });
            pos = end;
        } else {
            let (_, end) = value_span(bytes, kind, pos, 0)?;
            pos = end;
        }
    }
}

/// Parses the entries of the `shortcuts` map, to just after its closing `0x08`.
fn parse_entries(bytes: &[u8], mut pos: usize, depth: usize) -> Option<(Vec<Entry>, usize)> {
    let mut entries = Vec::new();
    loop {
        let start = pos;
        let kind = *bytes.get(pos)?;
        pos += 1;
        if kind == KIND_END {
            return Some((entries, pos));
        }
        if kind != KIND_MAP {
            return None;
        }
        let key_end = find_nul(bytes, pos)?;
        let key = bytes[pos..key_end].to_vec();
        pos = key_end + 1;
        let (fields, end) = parse_fields(bytes, pos, depth + 1)?;
        entries.push(Entry {
            key,
            start,
            end,
            fields,
        });
        pos = end;
    }
}

/// Parses one map's fields, from just after its key to just after its closing `0x08`.
fn parse_fields(bytes: &[u8], mut pos: usize, depth: usize) -> Option<(Vec<Field>, usize)> {
    let mut fields = Vec::new();
    loop {
        let start = pos;
        let kind = *bytes.get(pos)?;
        pos += 1;
        if kind == KIND_END {
            return Some((fields, pos));
        }
        let key_end = find_nul(bytes, pos)?;
        let key = bytes[pos..key_end].to_vec();
        pos = key_end + 1;
        let (value_end, end) = value_span(bytes, kind, pos, depth)?;
        fields.push(Field {
            key,
            kind,
            start,
            value_start: pos,
            value_end,
            end,
        });
        pos = end;
    }
}

/// The value's end and the offset just after a value of `kind` at `pos`; `depth` is the nesting
/// level of the map that holds it.
fn value_span(bytes: &[u8], kind: u8, pos: usize, depth: usize) -> Option<(usize, usize)> {
    match kind {
        KIND_MAP => {
            if depth >= MAX_DEPTH {
                return None;
            }
            let end = skip_fields(bytes, pos, depth + 1)?;
            Some((end - 1, end))
        }
        KIND_STRING => {
            let end = find_nul(bytes, pos)? + 1;
            Some((end - 1, end))
        }
        KIND_INT32 | KIND_FLOAT32 | KIND_POINTER | KIND_COLOR => {
            let end = pos.checked_add(4)?;
            (end <= bytes.len()).then_some((end, end))
        }
        KIND_WIDE => wide_end(bytes, pos),
        KIND_UINT64 | KIND_INT64 => {
            let end = pos.checked_add(8)?;
            (end <= bytes.len()).then_some((end, end))
        }
        _ => None,
    }
}

/// Skips one map's fields from just after its key, to just after its closing `0x08`.
fn skip_fields(bytes: &[u8], mut pos: usize, depth: usize) -> Option<usize> {
    loop {
        let kind = *bytes.get(pos)?;
        pos += 1;
        if kind == KIND_END {
            return Some(pos);
        }
        let key_end = find_nul(bytes, pos)?;
        pos = key_end + 1;
        let (_, end) = value_span(bytes, kind, pos, depth)?;
        pos = end;
    }
}

/// The value span and end of a NUL-terminated UTF-16 string.
fn wide_end(bytes: &[u8], mut pos: usize) -> Option<(usize, usize)> {
    loop {
        let next = pos.checked_add(2)?;
        if next > bytes.len() {
            return None;
        }
        if bytes[pos] == 0 && bytes[pos + 1] == 0 {
            return Some((pos, next));
        }
        pos = next;
    }
}

fn find_nul(bytes: &[u8], from: usize) -> Option<usize> {
    bytes
        .get(from..)?
        .iter()
        .position(|&byte| byte == 0)
        .map(|offset| from + offset)
}

/// The first field of `entry` named `name`, in any case.
pub(super) fn field<'a>(entry: &'a Entry, name: &str) -> Option<&'a Field> {
    entry
        .fields
        .iter()
        .find(|field| field.key.eq_ignore_ascii_case(name.as_bytes()))
}

/// The text of a string field.
pub(super) fn text<'a>(bytes: &'a [u8], field: &Field) -> Option<&'a [u8]> {
    if field.kind != KIND_STRING {
        return None;
    }
    bytes.get(field.value_start..field.value_end)
}

/// The CRC-32 (IEEE) over UTF-8 bytes, with the high bit of a shortcut's id set.
pub(super) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            if (crc & 1) == 1 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// The id Steam derives from a quoted exe path and a shortcut's name.
pub(super) fn appid(quoted_exe: &str, name: &str) -> u32 {
    let mut data = Vec::with_capacity(quoted_exe.len() + name.len());
    data.extend_from_slice(quoted_exe.as_bytes());
    data.extend_from_slice(name.as_bytes());
    crc32(&data) | 0x8000_0000
}

fn quote(path: &str) -> String {
    format!("\"{path}\"")
}

fn push_string(out: &mut Vec<u8>, key: &[u8], value: &[u8]) {
    out.push(KIND_STRING);
    out.extend_from_slice(key);
    out.push(0);
    out.extend_from_slice(value);
    out.push(0);
}

fn push_int(out: &mut Vec<u8>, key: &str, value: u32) {
    out.push(KIND_INT32);
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    out.extend_from_slice(&value.to_le_bytes());
}

/// One shortcut entry as Steam writes one, under the map key `index`, with its closing `0x08`.
fn entry_bytes(index: &str, desired: &Desired<'_>) -> Vec<u8> {
    let quoted_exe = quote(desired.exe);
    let quoted_start = quote(desired.start_dir);
    let mut out = Vec::new();
    out.push(KIND_MAP);
    out.extend_from_slice(index.as_bytes());
    out.push(0);
    push_int(&mut out, "appid", appid(&quoted_exe, APP_NAME));
    push_string(&mut out, b"AppName", APP_NAME.as_bytes());
    push_string(&mut out, b"Exe", quoted_exe.as_bytes());
    push_string(&mut out, b"StartDir", quoted_start.as_bytes());
    push_string(&mut out, b"icon", desired.icon.as_bytes());
    push_string(&mut out, b"ShortcutPath", b"");
    push_string(&mut out, b"LaunchOptions", b"--play");
    push_int(&mut out, "IsHidden", 0);
    push_int(&mut out, "AllowDesktopConfig", 1);
    push_int(&mut out, "AllowOverlay", 1);
    push_int(&mut out, "OpenVR", 0);
    push_int(&mut out, "Devkit", 0);
    push_string(&mut out, b"DevkitGameID", b"");
    push_int(&mut out, "DevkitOverrideAppID", 0);
    push_int(&mut out, "LastPlayTime", 0);
    push_string(&mut out, b"FlatpakAppID", b"");
    out.push(KIND_MAP);
    out.extend_from_slice(b"tags");
    out.push(0);
    out.extend_from_slice(&[KIND_END, KIND_END]);
    out
}

/// A new `shortcuts.vdf` holding our entry as number 0.
pub(super) fn fresh(desired: &Desired<'_>) -> Vec<u8> {
    let mut out = Vec::from(HEADER);
    out.extend_from_slice(&entry_bytes("0", desired));
    out.extend_from_slice(&[KIND_END, KIND_END]);
    out
}

/// `bytes` with our entry added under the lowest free number, every other byte the same.
pub(super) fn insert(bytes: &[u8], parsed: &Shortcuts, desired: &Desired<'_>) -> Vec<u8> {
    let used: BTreeSet<u64> = parsed
        .entries
        .iter()
        .filter_map(|entry| std::str::from_utf8(&entry.key).ok()?.parse().ok())
        .collect();
    let index = (0_u64..)
        .find(|number| !used.contains(number))
        .expect("a shortcut file cannot hold every number");
    let entry = entry_bytes(&index.to_string(), desired);
    let mut out = Vec::with_capacity(bytes.len() + entry.len());
    out.extend_from_slice(&bytes[..parsed.root_end]);
    out.extend_from_slice(&entry);
    out.extend_from_slice(&bytes[parsed.root_end..]);
    out
}

/// `bytes` with the three fields of `entry` set to `desired`, every other byte the same. The bool
/// says whether anything changed.
pub(super) fn correct(bytes: &[u8], entry: &Entry, desired: &Desired<'_>) -> (Vec<u8>, bool) {
    let quoted_exe = quote(desired.exe);
    let quoted_start = quote(desired.start_dir);
    let wanted = [
        ("exe", quoted_exe.as_str(), "Exe"),
        ("StartDir", quoted_start.as_str(), "StartDir"),
        ("icon", desired.icon, "icon"),
    ];
    let mut edits: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    let mut inserts = Vec::new();
    for (name, value, canonical) in wanted {
        match field(entry, name) {
            None => push_string(&mut inserts, canonical.as_bytes(), value.as_bytes()),
            Some(found) => {
                if text(bytes, found) == Some(value.as_bytes()) {
                    continue;
                }
                if found.kind == KIND_STRING {
                    edits.push((
                        found.value_start,
                        found.value_end,
                        value.as_bytes().to_vec(),
                    ));
                } else {
                    let mut encoded = Vec::new();
                    push_string(&mut encoded, &found.key, value.as_bytes());
                    edits.push((found.start, found.end, encoded));
                }
            }
        }
    }
    if !inserts.is_empty() {
        let before_close = entry.end - 1;
        edits.push((before_close, before_close, inserts));
    }
    if edits.is_empty() {
        return (bytes.to_vec(), false);
    }
    edits.sort_by_key(|(start, _, _)| *start);
    let mut out = Vec::with_capacity(bytes.len());
    let mut cursor = 0;
    for (start, end, replacement) in edits {
        out.extend_from_slice(&bytes[cursor..start]);
        out.extend_from_slice(&replacement);
        cursor = end;
    }
    out.extend_from_slice(&bytes[cursor..]);
    (out, true)
}

/// Whether `entry` is SixStar's own: its `Exe` names a file called sixstar or the wrapper, and its
/// launch options hold `--play`.
pub(super) fn ours(bytes: &[u8], entry: &Entry, wrapper: &str) -> bool {
    let Some(exe) = field(entry, "exe").and_then(|field| text(bytes, field)) else {
        return false;
    };
    let exe = String::from_utf8_lossy(exe);
    let path = exe.trim().trim_matches('"').trim();
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let named_sixstar = {
        let lower = name.to_ascii_lowercase();
        match lower.strip_prefix("sixstar") {
            Some("") => true,
            Some(rest) => !rest.starts_with(|character: char| character.is_alphanumeric()),
            None => false,
        }
    };
    if !named_sixstar && !name.eq_ignore_ascii_case(wrapper) {
        return false;
    }
    field(entry, "LaunchOptions")
        .and_then(|field| text(bytes, field))
        .is_some_and(|options| {
            String::from_utf8_lossy(options)
                .split_whitespace()
                .any(|token| token.trim_matches('"') == "--play")
        })
}
