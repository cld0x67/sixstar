//! The signed list: which larp, Proton, presets, fixes, builds and mods everyone gets.
//!
//! A list comes from a web host nobody has to trust, so it counts only with the maker's signature
//! over its raw bytes, and that is checked before one of them is read as JSON. What a signed list
//! may say is bounded by the rules in `content` and the table in `setting`.
//!
//! The accepted list lies in the caller's folder with its signature, every key handover and the
//! last list that named hosts. Each start checks them again from the key the launcher was built
//! with, so the folder is trusted no more than a host is.

mod built_in;
mod content;
pub mod export;
mod setting;

use std::cmp::Ordering;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use content::Key;
pub(in crate::engine) use content::excerpt;
#[cfg(any(target_os = "linux", windows))]
pub(crate) use content::is_within;
pub use content::{
    ArchiveBudget, ArchiveFault, Build, CardMaker, Choice, Component, Crash, Date, Dropped,
    DroppedKind, Engine, Fault, File, Fix, Helper, Kind, Larp, Launcher, LauncherFile, LeftOut,
    List, Measurement, Mod, ModFile, Need, Preset, Reason, Recompile, Remedy, Size, Soon, Source,
    System, When, archive_members, is_address, is_host_base, is_local_host, is_repository_link,
};
pub(crate) use content::{is_hidden, is_inside, is_own_build_id, is_word};
use minisign_verify::{Error as SignatureError, PublicKey, Signature};
use serde::{Deserialize, Serialize};
pub use setting::{
    ALLOWED, Allowed, Brought, Control, DefaultValue, Destination, F10, Heading, LetThrough,
    Overrides, Place, Rules, Setting, Values, Variable,
};
pub(crate) use setting::{Typed, split_custom};
#[cfg(any(target_os = "linux", windows))]
pub(crate) use setting::{custom_text, custom_valid, escaped};

const FILE: &str = "list.json";
const TEMP_FILE: &str = "list.json.tmp";
/// Room for 1024 mods of the harvest's length.
pub(crate) const MAX_LIST: usize = 4 << 20;
/// The longest kind `minisign` makes has about 10,600 bytes.
pub(crate) const MAX_SIGNATURE: usize = 16 << 10;
/// Room for one list and several changes of the key.
const MAX_KEPT: usize = 8 * MAX_LIST;
/// `O_NONBLOCK` of the system's `fcntl.h`.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
const NONBLOCK: i32 = 0o4000;
#[cfg(target_os = "macos")]
const NONBLOCK: i32 = 0x4;
#[cfg(all(
    unix,
    not(any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        target_os = "macos"
    ))
))]
compile_error!("the value of O_NONBLOCK on this system is not known here");

/// The list in use and the key the next one needs.
#[derive(Debug)]
pub struct Lists {
    folder: PathBuf,
    /// Signs the next list.
    key: Key,
    current: List,
    /// The official list hosts in use, kept from the last list that named any.
    hosts: Vec<String>,
    /// What `current` was read from.
    text: String,
    /// What the kept file holds; empty while the built-in list is in use.
    kept: Vec<Signed>,
    refused_at_start: Option<Refused>,
    /// The list the launcher was built with.
    built_in: String,
    /// The key that signs the first list after the built-in one.
    first_key: Key,
}

impl Lists {
    /// The newer of the list kept in `folder` and the one the launcher was built with.
    pub fn open(folder: &Path) -> Self {
        Self::open_from(folder, built_in::KEY, built_in::LIST)
            .expect("the list and the key in the program are sound")
    }

    /// Like [`Lists::open`], with another key and another list in the place of the built-in ones.
    pub fn open_from(folder: &Path, key: &str, built_in: &str) -> Result<Self, Refused> {
        let key = content::public_key("key", key)?;
        let current = List::read(built_in)?;
        let key = current.next_key().cloned().unwrap_or(key);
        let hosts = current.hosts.clone();
        let mut lists = Self {
            folder: folder.to_owned(),
            first_key: key.clone(),
            key,
            current,
            hosts,
            text: built_in.to_owned(),
            kept: Vec::new(),
            refused_at_start: None,
            built_in: built_in.to_owned(),
        };
        lists.refused_at_start = read_kept(&folder.join(FILE))
            .and_then(|kept| lists.take_kept(kept))
            .err();
        Ok(lists)
    }

    /// Takes the list the folder keeps by now when it is newer than the one in use: another
    /// launcher of the person's may have accepted one since this one read the folder.
    pub(crate) fn catch_up(&mut self) {
        let kept = Self::open_from(&self.folder, &self.first_key.text, &self.built_in);
        if let Ok(kept) = kept
            && kept.current.serial > self.current.serial
        {
            *self = kept;
        }
    }

    pub fn current(&self) -> &List {
        &self.current
    }

    /// The official list hosts in use: the last list's that named any, or the built-in list's.
    pub(crate) fn hosts(&self) -> &[String] {
        &self.hosts
    }

    /// The key the next list has to be signed with, as a list names it in `next_key`. A list
    /// signed with another key is refused as [`Refused::ForeignKey`] until the list that hands
    /// over from this key is accepted.
    pub fn trusted_key(&self) -> &str {
        &self.key.text
    }

    /// Why the kept list did not count at the start, when there was one that did not.
    pub fn refused_at_start(&self) -> Option<&Refused> {
        self.refused_at_start.as_ref()
    }

    /// Takes a list and its signature as a host sent them. The list is kept in the folder before
    /// it counts; a refused one changes nothing.
    pub fn accept(&mut self, list: &[u8], signature: &[u8]) -> Result<Accepted, Refused> {
        let text = signed_text(list, signature, &self.key.public)?;
        let new = List::read(text)?;
        let (offered, current) = (new.serial, self.current.serial);
        match offered.cmp(&current) {
            Ordering::Less => return Err(Refused::Older { offered, current }),
            Ordering::Equal if text == self.text => return Ok(Accepted::Unchanged),
            Ordering::Equal => return Err(Refused::SameSerial { serial: offered }),
            Ordering::Greater => {}
        }
        let mut kept = self.kept.clone();
        kept.retain(|signed| signed.hands_over || (new.hosts.is_empty() && signed.names_hosts));
        kept.push(Signed {
            list: text.to_owned(),
            signature: String::from_utf8_lossy(signature).into_owned(),
            hands_over: false,
            names_hosts: !new.hosts.is_empty(),
        });
        write_kept(&self.folder, &kept).map_err(|source| Refused::NotKept {
            path: self.folder.clone(),
            source,
        })?;
        self.start_using(new, kept);
        Ok(Accepted::New)
    }

    /// The list in use and its signature, both as they came; the built-in list has no signature.
    pub(crate) fn current_signed(&self) -> (&str, &str) {
        self.kept
            .last()
            .map_or((self.built_in.as_str(), ""), |last| {
                (last.list.as_str(), last.signature.as_str())
            })
    }

    /// Reads a list as [`Lists::current_signed`] gave it at some time: the built-in list, or one
    /// signed by a key this launcher has trusted since it was built.
    pub(crate) fn read_earlier(&self, list: &str, signature: &str) -> Result<List, Refused> {
        if signature.is_empty() {
            let recorded = List::read(list)?;
            let built_in = List::read(&self.built_in)?;
            return if is_earlier_built_in(&recorded, &built_in) {
                Ok(recorded)
            } else {
                Err(Refused::NoSignature)
            };
        }
        let mut key = self.first_key.clone();
        let mut handovers = self.kept.iter().filter(|signed| signed.hands_over);
        loop {
            match signed_text(list.as_bytes(), signature.as_bytes(), &key.public) {
                Err(Refused::ForeignKey) => {}
                signed => return List::read(signed?),
            }
            let next = handovers
                .next()
                .and_then(|handover| handover.read(&key.public).ok())
                .and_then(|handover| handover.next_key().cloned());
            key = next.ok_or(Refused::ForeignKey)?;
        }
    }

    /// Follows the kept lists from key to key and uses the last one when it is the newer one.
    fn take_kept(&mut self, mut kept: Vec<Signed>) -> Result<(), Refused> {
        let Some(last) = kept.pop() else {
            return Ok(());
        };
        let mut key = self.key.clone();
        let mut previous = None;
        let mut hosts = None;
        let mut extra = false;
        let mut ordered = true;
        for signed in &mut kept {
            // A later built-in key can skip the prefix it no longer verifies. Never use its hosts.
            let Ok(list) = signed.read(&key.public) else {
                ordered &= previous.is_none();
                continue;
            };
            ordered &= previous.is_none_or(|serial| serial < list.serial);
            previous = Some(list.serial);
            if let Some(next) = list.next_key().filter(|next| next.public != key.public) {
                signed.hands_over = true;
                key = next.clone();
            } else {
                // The only other predecessor the writer keeps proves the inherited hosts.
                ordered &= !extra && !list.hosts.is_empty();
                extra = true;
            }
            if list.serial > self.current.serial && !list.hosts.is_empty() {
                signed.names_hosts = true;
                hosts = Some(list.hosts);
            }
        }
        let newest = last.read(&key.public)?;
        if newest.serial > self.current.serial {
            ordered &= previous.is_none_or(|serial| serial < newest.serial);
            let inherit = ordered && newest.hosts.is_empty();
            if inherit && let Some(hosts) = hosts {
                self.hosts = hosts;
            }
            kept.retain(|signed| signed.hands_over || (inherit && signed.names_hosts));
            kept.push(last);
            self.key = key;
            self.start_using(newest, kept);
        }
        Ok(())
    }

    /// `kept` ends with the list `new` was read from.
    fn start_using(&mut self, new: List, mut kept: Vec<Signed>) {
        if let Some(last) = kept.last_mut() {
            self.text.clone_from(&last.list);
            last.names_hosts = !new.hosts.is_empty();
            last.hands_over = new
                .next_key()
                .is_some_and(|next| next.public != self.key.public);
        }
        if let Some(next) = new.next_key() {
            self.key = next.clone();
        }
        if !new.hosts.is_empty() {
            self.hosts.clone_from(&new.hosts);
        }
        self.kept = kept;
        self.current = new;
    }
}

/// Whether a list recorded without a signature is the launcher's built-in list as an earlier
/// launcher wrote it: the same entries and files, though it may lack the hosts the built-in list
/// now names, and may name fewer of a file's addresses (an official address added since). Every
/// address it names is still one of that built-in file's own.
fn is_earlier_built_in(recorded: &List, built_in: &List) -> bool {
    let mut recorded = recorded.clone();
    let mut built_in = built_in.clone();
    recorded.hosts.clear();
    built_in.hosts.clear();
    if recorded.larp.len() != built_in.larp.len()
        || recorded.helpers.len() != built_in.helpers.len()
        || recorded.mods.len() != built_in.mods.len()
        || !same_component(&mut recorded.proton, &built_in.proton)
        || !same_component(&mut recorded.umu, &built_in.umu)
        || !same_component(&mut recorded.sdl3, &built_in.sdl3)
        || !same_component(&mut recorded.d3dcompiler, &built_in.d3dcompiler)
    {
        return false;
    }
    if let (Some(recorded), Some(built_in)) = (&mut recorded.launcher, &built_in.launcher)
        && (recorded.files.len() != built_in.files.len()
            || !recorded
                .files
                .iter_mut()
                .zip(&built_in.files)
                .all(|(recorded, built_in)| same_file(&mut recorded.file, &built_in.file)))
    {
        return false;
    }
    let larps = recorded
        .larp
        .iter_mut()
        .zip(&built_in.larp)
        .all(|(recorded, built_in)| same_file(&mut recorded.file, &built_in.file));
    let mods = recorded
        .mods
        .iter_mut()
        .zip(&built_in.mods)
        .all(|(recorded, built_in)| {
            recorded.files.len() == built_in.files.len()
                && recorded
                    .files
                    .iter_mut()
                    .zip(&built_in.files)
                    .all(|(recorded, built_in)| same_file(&mut recorded.file, &built_in.file))
        });
    larps && mods && recorded == built_in
}

fn same_component(recorded: &mut Component, built_in: &Component) -> bool {
    recorded.files.len() == built_in.files.len()
        && recorded
            .files
            .iter_mut()
            .zip(&built_in.files)
            .all(|(recorded, built_in)| same_file(recorded, built_in))
}

fn same_file(recorded: &mut File, built_in: &File) -> bool {
    if !recorded
        .addresses
        .iter()
        .all(|address| built_in.addresses.contains(address))
    {
        return false;
    }
    recorded.addresses.clone_from(&built_in.addresses);
    true
}

/// What became of a list that was not refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accepted {
    New,
    /// It is the one in use already.
    Unchanged,
}

/// Why a list does not count. The one before it stays in use.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("the list is larger than {limit} bytes")]
    TooLarge { limit: usize },
    #[error("the list has no signature")]
    NoSignature,
    #[error("the signature of the list cannot be read")]
    BadSignature,
    /// Not signed with [`Lists::trusted_key`]: the list that hands over from that key comes first.
    #[error("the list is signed with a key this launcher does not trust")]
    ForeignKey,
    #[error("the list is not the one that was signed")]
    Changed,
    #[error("the list has format {format}: a newer launcher is needed to read it")]
    NewerFormat { format: u64 },
    #[error("the list cannot be read: {detail}")]
    Unreadable { detail: String },
    #[error("the {part} entry of the list cannot be used: {why}")]
    Broken { part: &'static str, why: Fault },
    #[error("the list has number {offered}, older than number {current} in use")]
    Older { offered: u64, current: u64 },
    #[error("the list differs from the one in use but has the same number {serial}")]
    SameSerial { serial: u64 },
    #[error("the kept list {} cannot be read: {source}", path.display())]
    KeptUnreadable { path: PathBuf, source: io::Error },
    #[error("cannot keep the list in {}: {source}", path.display())]
    NotKept { path: PathBuf, source: io::Error },
}

/// A list with its signature, both exactly as they came.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Signed {
    list: String,
    signature: String,
    /// Whether the lists after it are signed with another key than this one.
    #[serde(skip)]
    hands_over: bool,
    #[serde(skip)]
    names_hosts: bool,
}

impl Signed {
    fn read(&self, key: &PublicKey) -> Result<List, Refused> {
        let text = signed_text(self.list.as_bytes(), self.signature.as_bytes(), key)?;
        List::read(text)
    }
}

/// The text of a list, once its signature holds.
fn signed_text<'a>(list: &'a [u8], signature: &[u8], key: &PublicKey) -> Result<&'a str, Refused> {
    if list.len() > MAX_LIST {
        return Err(Refused::TooLarge { limit: MAX_LIST });
    }
    if signature.trim_ascii().is_empty() {
        return Err(Refused::NoSignature);
    }
    if signature.len() > MAX_SIGNATURE {
        return Err(Refused::BadSignature);
    }
    let signature = str::from_utf8(signature)
        .ok()
        .and_then(|text| Signature::decode(text).ok())
        .ok_or(Refused::BadSignature)?;
    key.verify(list, &signature, false)
        .map_err(|error| match error {
            SignatureError::InvalidSignature => Refused::Changed,
            SignatureError::UnexpectedKeyId => Refused::ForeignKey,
            // A key of the other family (Ed25519 or SLH-DSA) and a legacy signature by this key
            // both end here; allowing legacy signatures takes only the second past the check.
            SignatureError::UnexpectedAlgorithm
                if matches!(
                    key.verify(list, &signature, true),
                    Err(SignatureError::UnexpectedAlgorithm)
                ) =>
            {
                Refused::ForeignKey
            }
            SignatureError::InvalidEncoding
            | SignatureError::IoError(_)
            | SignatureError::UnexpectedAlgorithm
            | SignatureError::UnsupportedAlgorithm
            | SignatureError::UnsupportedLegacyMode => Refused::BadSignature,
        })?;
    str::from_utf8(list).map_err(|error| Refused::Unreadable {
        detail: error.to_string(),
    })
}

/// What the kept file holds, unchecked; nothing when there is none.
fn read_kept(file: &Path) -> Result<Vec<Signed>, Refused> {
    let unreadable = |source| Refused::KeptUnreadable {
        path: file.to_owned(),
        source,
    };
    let Some(bytes) = read_whole(file, MAX_KEPT).map_err(unreadable)? else {
        return Ok(Vec::new());
    };
    match serde_json::from_slice::<Vec<Signed>>(&bytes) {
        Ok(kept) if !kept.is_empty() => Ok(kept),
        Ok(_) | Err(_) => Err(unreadable(ErrorKind::InvalidData.into())),
    }
}

/// What a file of the launcher's own holds, up to `limit` bytes; nothing when there is no file.
pub(crate) fn read_whole(file: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    // A pipe would hold the open until a writer comes and a device would never end: the open does
    // not wait, and the opened handle is judged, so that a swap under the name changes nothing.
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(NONBLOCK);
    let opened = match options.open(file) {
        Ok(opened) => opened,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !opened.metadata()?.is_file() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "it is not a plain file",
        ));
    }
    let mut bytes = Vec::new();
    let most = u64::try_from(limit).map_or(u64::MAX, |limit| limit.saturating_add(1));
    opened.take(most).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(ErrorKind::FileTooLarge.into());
    }
    Ok(Some(bytes))
}

fn write_kept(folder: &Path, kept: &[Signed]) -> io::Result<()> {
    let bytes = serde_json::to_vec(kept)?;
    if bytes.len() > MAX_KEPT {
        return Err(ErrorKind::FileTooLarge.into());
    }
    write_whole(folder, FILE, TEMP_FILE, &bytes)
}

/// Writes the file beside the old one and puts it in its place with one rename, so that a kill
/// leaves the old one or the new one. The folder is the launcher's alone, and so is the file.
pub(crate) fn write_whole(
    folder: &Path,
    name: &str,
    temporary_name: &str,
    bytes: &[u8],
) -> io::Result<()> {
    let mut new_folder = DirBuilder::new();
    new_folder.recursive(true);
    let mut new_file = OpenOptions::new();
    new_file.write(true).create_new(true);
    #[cfg(unix)]
    {
        new_folder.mode(0o700);
        new_file.mode(0o600);
    }
    new_folder.create(folder)?;
    let temporary = folder.join(temporary_name);
    // A link to a file of the person can have the name already: it is removed, never opened.
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        Ok(()) | Err(_) => {}
    }
    let mut file = new_file.open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, folder.join(name))?;
    #[cfg(target_os = "linux")]
    fs::File::open(folder)?.sync_all()?;
    // No way to flush a folder's own list of names exists on macOS or Windows; the file's bytes
    // are on the disk by now.
    Ok(())
}

/// Why the allowed list refuses a variable, for the window's form and a start in a terminal.
pub fn refused_variable(name: &str) -> String {
    format!("{name} isn't on the allowed list. Unlisted settings in Settings, Proton lifts that.")
}
