//! The checks a story save's Xbox wrap must pass without a key: the ASAV header, its checksum,
//! the Save Game Header made from it, and larp's container folder name.
//!
//! The checksum, the Save Game Header and the container-folder hash are carried over from Save
//! Garage (https://github.com/NotHGM/save-garage, GPL-3.0, as SixStar); its `engine/xboxsave.py`
//! and `engine/platforms.py` hold the same rules.

use std::io;

pub(super) const USER_FOLDER: &str = "0009000000000001";
pub(super) const SCID: &str = "00000000-0000-0000-0000-00007952987a";
pub(super) const DATA_BLOB: &str = "Save Game Data";
pub(super) const HEADER_BLOB: &str = "Save Game Header";

const HDR: usize = 0x170;
const TAG: u32 = 32;
const SEED: u32 = 0x4BF6_72ED;
const MAX_JSAV: u32 = 64 << 20;
const SGH_SIZE: usize = 296;
const SGH_VERSION: u32 = 6;
const STORY_FLAGS: u32 = 0x180;
const STORY_MODE: u32 = 3;
const XBOX_VERSION: u32 = 2;

/// A slot folder's `SARCnnnn` part and whether the folder carries larp's `~<hash>` suffix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SlotFolder<'a> {
    pub(super) slot: &'a str,
    pub(super) larp: bool,
}

/// Whether `name` is a story slot's bare name: `SARC` and four digits.
pub(super) fn is_slot_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 8 && bytes.starts_with(b"SARC") && bytes[4..].iter().all(u8::is_ascii_digit)
}

/// `SARC0003` and `SARC0003~f3a9b3e1a0576ae3` as story slot folders; `None` for anything else.
/// Larp's shape counts in any letter case, for the check against [`container_folder`] to refuse.
pub(super) fn slot_folder(name: &str) -> Option<SlotFolder<'_>> {
    if is_slot_name(name) {
        return Some(SlotFolder {
            slot: name,
            larp: false,
        });
    }
    let (slot, hash) = name.split_once('~')?;
    if !is_slot_name(&slot.to_ascii_uppercase())
        || hash.len() != 16
        || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(SlotFolder { slot, larp: true })
}

/// The version number of a `v<N>` folder, as the game reads it.
pub(super) fn version_number(name: &str) -> Option<u64> {
    let digits = name.strip_prefix('v')?;
    if digits.is_empty()
        || digits.len() > 15
        || digits.starts_with('0')
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    digits.parse().ok()
}

/// FNV-1a 64 over the UTF-8 bytes of `name`.
pub(super) fn fnv1a64(name: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in name.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// `SARC0003` as larp's container folder: `SARC0003~<FNV-1a 64>`, lower-case hex.
pub(super) fn container_folder(slot: &str) -> String {
    format!("{slot}~{:016x}", fnv1a64(slot))
}

/// The list of names of a slot folder Save Garage makes: slot, display name, then the blobs.
pub(super) fn manifest(slot: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for name in [slot, slot, DATA_BLOB, HEADER_BLOB] {
        let bytes = name.as_bytes();
        let size = u32::try_from(bytes.len()).expect("a blob name is shorter than 4 GiB");
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

/// `[name, display, blob names...]` of a list of names, or `None` when it does not read.
pub(super) fn parse_manifest(bytes: &[u8]) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut at = 0_usize;
    while at < bytes.len() {
        let size = usize::try_from(le_u32(bytes, at)?).ok()?;
        at += 4;
        if size > 4096 || at.checked_add(size)? > bytes.len() {
            return None;
        }
        let name = std::str::from_utf8(&bytes[at..at + size]).ok()?;
        names.push(name.to_owned());
        at += size;
    }
    (names.len() >= 2).then_some(names)
}

fn joaat_update(mut hash: u32, data: &[u8]) -> u32 {
    for byte in data {
        let signed = i32::from(*byte as i8);
        hash = hash.wrapping_add(signed.cast_unsigned());
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
    }
    hash
}

fn joaat_finish(mut hash: u32) -> u32 {
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash.wrapping_add(hash << 15)
}

/// Jenkins one-at-a-time over signed bytes, as the game hashes.
pub(super) fn joaat_signed(data: &[u8], seed: u32) -> u32 {
    joaat_finish(joaat_update(seed, data))
}

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let raw = bytes.get(at..at.checked_add(4)?)?;
    let mut word = [0_u8; 4];
    word.copy_from_slice(raw);
    Some(u32::from_le_bytes(word))
}

/// What a story save's data blob turned out to be.
#[derive(Clone, Debug)]
pub(super) enum Story {
    /// Still the PS5 container: version 1 of the format.
    Ps5,
    /// Not a story container the game would read.
    Damaged,
    /// A valid Xbox story container; its Save Game Header can be made from it.
    Valid(Box<StoryInfo>),
}

/// The fields of a valid Xbox story container, and the hash the Save Game Header needs.
#[derive(Clone, Debug)]
pub(super) struct StoryInfo {
    header: [u8; HDR],
    slot: String,
    end: u32,
    data_hash: u32,
    len: u64,
}

impl StoryInfo {
    pub(super) fn slot(&self) -> &str {
        &self.slot
    }

    /// The 296 bytes a Save Game Header must be for this data, or `None` when it cannot be one.
    pub(super) fn save_game_header(&self) -> Option<[u8; SGH_SIZE]> {
        if u64::from(self.end) != self.len {
            return None;
        }
        let size = u32::try_from(self.len).ok()?;
        let mut blob = [0_u8; SGH_SIZE];
        put_u32(&mut blob, 0, SGH_VERSION);
        put_u32(&mut blob, 4, size);
        put_u32(&mut blob, 8, self.data_hash);
        blob[0x10..0x18].copy_from_slice(&self.header[0x20..0x28]);
        blob[0x18..0x1C].copy_from_slice(&self.header[0x154..0x158]);
        blob[0x1C..0x24].copy_from_slice(&self.header[0x18..0x20]);
        blob[0x24..0x124].copy_from_slice(&self.header[0x28..0x128]);
        let chain = header_chain(&blob);
        put_u32(&mut blob, 0x0C, chain);
        Some(blob)
    }
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn header_chain(blob: &[u8; SGH_SIZE]) -> u32 {
    let mut hash = 0_u32;
    for (start, end) in [
        (0x10, 0x18),
        (0x24, 0x124),
        (0x18, 0x1C),
        (0x1C, 0x20),
        (0x20, 0x24),
        (0x08, 0x0C),
    ] {
        hash = joaat_signed(&blob[start..end], hash);
    }
    hash
}

/// Reads a story save's data blob and says whether it is a valid Xbox story container.
///
/// `len` is the size the source gave for the blob; the stream must hold that many bytes.
///
/// # Errors
///
/// Only the stream's own read failures; a container the checks refuse is [`Story::Damaged`].
pub(super) fn read_story(reader: &mut dyn io::Read, len: u64) -> io::Result<Story> {
    let mut prefix = Vec::with_capacity(HDR);
    let mut buffer = [0_u8; 16 * 1024];
    while prefix.len() < HDR && (prefix.len() as u64) < len {
        let want = (HDR - prefix.len()).min(buffer.len());
        let count = reader.read(&mut buffer[..want])?;
        if count == 0 {
            break;
        }
        prefix.extend_from_slice(&buffer[..count]);
    }
    if prefix.len() >= 8 && &prefix[..4] == b"ASAV" && le_u32(&prefix, 4) == Some(1) {
        return Ok(Story::Ps5);
    }
    if prefix.len() < HDR {
        return Ok(Story::Damaged);
    }
    let Some(end) = parse_story_header(&prefix, len) else {
        return Ok(Story::Damaged);
    };
    let slot = slot_of(&prefix);
    let mut state = joaat_update(0, &prefix);
    let mut read = prefix.len() as u64;
    while read < len {
        let want = usize::try_from((len - read).min(buffer.len() as u64)).unwrap_or(buffer.len());
        let count = reader.read(&mut buffer[..want])?;
        if count == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        state = joaat_update(state, &buffer[..count]);
        read += count as u64;
    }
    let mut header = [0_u8; HDR];
    header.copy_from_slice(&prefix[..HDR]);
    Ok(Story::Valid(Box::new(StoryInfo {
        header,
        slot,
        end,
        data_hash: joaat_finish(state),
        len,
    })))
}

fn slot_of(prefix: &[u8]) -> String {
    let raw = &prefix[0x128..0x150];
    let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

/// The container's `end` field when the header passes every check Save Garage's
/// `check_story_header` makes, else `None`.
fn parse_story_header(prefix: &[u8], len: u64) -> Option<u32> {
    if prefix.len() < HDR || &prefix[..4] != b"ASAV" {
        return None;
    }
    let version = le_u32(prefix, 4)?;
    let kind = le_u32(prefix, 8)?;
    let mode = le_u32(prefix, 0x0C)?;
    let flags = le_u32(prefix, 0x10)?;
    let header_size = le_u32(prefix, 0x14)?;
    let clear = le_u32(prefix, 0x18)?;
    let decoded = le_u32(prefix, 0x1C)?;
    let end = le_u32(prefix, 0x168)?;
    let checksum = le_u32(prefix, 0x160)?;
    if header_size != u32::try_from(HDR).ok()? || version != XBOX_VERSION {
        return None;
    }
    if kind != 1 || mode != STORY_MODE || flags != STORY_FLAGS {
        return None;
    }
    if !is_slot_name(&slot_of(prefix)) {
        return None;
    }
    let mut header = [0_u8; HDR];
    header.copy_from_slice(&prefix[..HDR]);
    header[0x160..0x164].fill(0);
    if joaat_signed(&header, SEED) != checksum {
        return None;
    }
    if end < HDR as u32 + 16 + TAG || (end - HDR as u32 - TAG) % 16 != 0 {
        return None;
    }
    if u64::from(end) > len {
        return None;
    }
    if clear <= HDR as u32 || clear > end - TAG {
        return None;
    }
    if decoded <= HDR as u32 || decoded > HDR as u32 + MAX_JSAV {
        return None;
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    struct StoryFixture {
        slot: &'static str,
        index: u32,
        autosave: u32,
        title: &'static str,
        checksum: u32,
        data_hash: u32,
        chain: u32,
    }

    const SARC_0003: StoryFixture = StoryFixture {
        slot: "SARC0003",
        index: 3,
        autosave: 0,
        title: "(Test) Slam Dunk",
        checksum: 0x14c7_a6b1,
        data_hash: 0x5525_f10f,
        chain: 0x0fe4_baa1,
    };

    fn utf16(text: &str, out: &mut [u8]) {
        let mut at = 0;
        for unit in text.encode_utf16() {
            out[at..at + 2].copy_from_slice(&unit.to_le_bytes());
            at += 2;
        }
    }

    fn fixture_data(fixture: StoryFixture, checksum: u32, flags: u32) -> Vec<u8> {
        let mut data = vec![0_u8; 0x1a0];
        data[..4].copy_from_slice(b"ASAV");
        put_u32(&mut data, 4, 2);
        put_u32(&mut data, 8, 1);
        put_u32(&mut data, 0x0c, 3);
        put_u32(&mut data, 0x10, flags);
        put_u32(&mut data, 0x14, 0x170);
        put_u32(&mut data, 0x18, 0x180);
        put_u32(&mut data, 0x1c, 0x370);
        data[0x20..0x28].copy_from_slice(&1_795_098_284_u64.to_le_bytes());
        utf16(fixture.title, &mut data[0x28..0x128]);
        let slot = fixture.slot.as_bytes();
        data[0x128..0x128 + slot.len()].copy_from_slice(slot);
        put_u32(&mut data, 0x150, fixture.autosave);
        put_u32(&mut data, 0x154, 0x001c_a430);
        data[0x158..0x15c].copy_from_slice(&32.67_f32.to_le_bytes());
        put_u32(&mut data, 0x15c, fixture.index);
        put_u32(&mut data, 0x160, checksum);
        put_u32(&mut data, 0x168, 0x1a0);
        for (at, byte) in data[0x170..0x180].iter_mut().enumerate() {
            *byte = at as u8;
        }
        data
    }

    fn fixture_header(fixture: StoryFixture, data_hash: u32, chain: u32) -> Vec<u8> {
        let mut header = vec![0_u8; 296];
        put_u32(&mut header, 0, 6);
        put_u32(&mut header, 4, 0x1a0);
        put_u32(&mut header, 8, data_hash);
        header[0x10..0x18].copy_from_slice(&1_795_098_284_u64.to_le_bytes());
        put_u32(&mut header, 0x18, 0x001c_a430);
        put_u32(&mut header, 0x1c, 0x180);
        put_u32(&mut header, 0x20, 0x370);
        utf16(fixture.title, &mut header[0x24..0x124]);
        put_u32(&mut header, 0x0c, chain);
        header
    }

    #[test]
    fn the_folder_hash_and_checksum_match_save_garages_known_values() {
        assert_eq!(container_folder("SARC0015"), "SARC0015~f3ad35e1a05a7da0");
        assert_eq!(container_folder("Player"), "Player~333dc56ddffd8ea0");
        assert_eq!(container_folder("SARC0003"), "SARC0003~f3a9b3e1a0576ae3");
        assert_eq!(joaat_signed(b"currency_cash", 0), 2_084_597_891);
        assert_eq!(
            joaat_signed(b"collectiblecardsswingerskingsilver", 0),
            0xdacf_ae14
        );
        assert_eq!(joaat_signed(b"collectiblesetscompleted", 0), 0xdc34_099e);
        assert_eq!(joaat_signed(b"\xff", 0), 0xae65_a494);
    }

    #[test]
    fn the_manifest_matches_save_garages_known_encoding() {
        let list = manifest("SARC0001");
        assert_eq!(&list[..4], &[8, 0, 0, 0]);
        assert_eq!(
            parse_manifest(&list).unwrap(),
            ["SARC0001", "SARC0001", "Save Game Data", "Save Game Header"]
        );
        for bad in [
            Vec::new(),
            b"\x08\0\0\0SARC".to_vec(),
            list[..list.len() - 1].to_vec(),
            1_048_576_u32.to_le_bytes().to_vec(),
        ] {
            assert_eq!(parse_manifest(&bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_story_checks_take_a_literal_fixture_and_make_its_header() {
        let data = fixture_data(SARC_0003, SARC_0003.checksum, 0x180);
        let header = fixture_header(SARC_0003, SARC_0003.data_hash, SARC_0003.chain);
        let Story::Valid(info) = read_story(&mut data.as_slice(), data.len() as u64).unwrap()
        else {
            panic!("the fixture is not a valid story container");
        };
        assert_eq!(info.slot(), "SARC0003");
        assert_eq!(
            info.save_game_header().unwrap().as_slice(),
            header.as_slice()
        );

        let mut ps5 = data.clone();
        ps5[4] = 1;
        assert!(matches!(
            read_story(&mut ps5.as_slice(), ps5.len() as u64).unwrap(),
            Story::Ps5
        ));
        let mut flags = data.clone();
        flags[0x10] = 0;
        assert!(matches!(
            read_story(&mut flags.as_slice(), flags.len() as u64).unwrap(),
            Story::Damaged
        ));
        let mut checksum = data;
        checksum[0x160] ^= 1;
        assert!(matches!(
            read_story(&mut checksum.as_slice(), checksum.len() as u64).unwrap(),
            Story::Damaged
        ));
        assert!(matches!(
            read_story(&mut [].as_slice(), 0).unwrap(),
            Story::Damaged
        ));
    }

    #[test]
    fn slot_and_version_names_are_read_as_the_game_reads_them() {
        assert!(is_slot_name("SARC0003"));
        assert!(!is_slot_name("SARC00030"));
        assert!(!is_slot_name("sarc0003"));
        assert_eq!(
            slot_folder("SARC0003~f3a9b3e1a0576ae3"),
            Some(SlotFolder {
                slot: "SARC0003",
                larp: true
            })
        );
        assert_eq!(
            slot_folder("SARC0003"),
            Some(SlotFolder {
                slot: "SARC0003",
                larp: false
            })
        );
        assert_eq!(slot_folder("Player~333dc56ddffd8ea0"), None);
        for other_case in ["SARC0003~F3A9B3E1A0576AE3", "sarc0003~f3a9b3e1a0576ae3"] {
            assert!(slot_folder(other_case).is_some_and(|folder| folder.larp));
        }
        assert_eq!(version_number("v1"), Some(1));
        assert_eq!(version_number("v1000"), Some(1000));
        assert_eq!(version_number("v3.new"), None);
        assert_eq!(version_number("v0"), None);
        assert_eq!(version_number("v01"), None);
    }
}
