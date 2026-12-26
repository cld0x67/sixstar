//! Turns one hand-written draft into the list the launcher accepts, with the files measured.

use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use minisign_verify::PublicKey;
use serde_json::{Value, json};
use sixstar::engine::list::{Date, List, Lists, Refused};

use crate::remote::{Fetched, Http, Remote};
use crate::report;

/// A public key any list is read under here: reading the list as the built-in one checks only
/// its form, and the tool holds no secret key.
const READ_KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
/// A place that cannot hold a kept `list.json`, so no folder on this computer is read.
#[cfg(unix)]
const NOWHERE: &str = "/dev/null";
/// Windows reserves `nul` and everything below it, so the read fails as it does beside `/dev/null`.
#[cfg(windows)]
const NOWHERE: &str = "nul";
const BUILT_IN: &str = include_str!("../../engine/list/built-in.json");
/// The launcher's `MAX_LIST` in `src/engine/list.rs`: its signature check refuses a larger list
/// before reading it.
const MAX_LIST: usize = 1 << 20;

#[derive(Debug)]
pub(crate) struct Options {
    pub(crate) draft: PathBuf,
    pub(crate) out: PathBuf,
    pub(crate) before: Option<PathBuf>,
    pub(crate) key: PathBuf,
    pub(crate) signing_key: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum Failure {
    #[error("cannot read the draft {}: {source}", .path.display())]
    DraftRead { path: PathBuf, source: io::Error },
    #[error("the draft is not JSON: {0}")]
    DraftJson(String),
    #[error("the draft is not a JSON object")]
    DraftNotObject,
    #[error("the draft has a serial: sixstar-list raises the serial itself")]
    DraftSerial,
    #[error("the draft cannot be used: {0}")]
    Draft(String),
    #[error("cannot read the list before {}: {source}", .path.display())]
    BeforeRead { path: PathBuf, source: io::Error },
    #[error("the list before {place} would not be accepted: {refused}")]
    BeforeRefused { place: String, refused: Refused },
    #[error("the list before is not JSON: {0}")]
    BeforeJson(String),
    #[error("the list before has the highest serial; no newer list can follow it")]
    SerialFull,
    #[error("the launcher of today would not accept this list: {0}")]
    Refused(Refused),
    #[error("the launcher of today would leave entries out:\n{0}")]
    LeftOut(String),
    #[error("stale_after {stale} is not after date {date}")]
    Stale { date: String, stale: String },
    #[error("the list is {size} bytes, larger than the launcher's {limit} bytes")]
    TooLarge { size: usize, limit: usize },
    #[error("cannot download {what}: {detail}")]
    Download { what: String, detail: String },
    #[error("cannot read larp's SHA256SUMS.txt at {url}: {detail}")]
    SumsRead { url: String, detail: String },
    #[error("larp's SHA256SUMS.txt at {url} has no row for {name}")]
    SumsMissing { url: String, name: String },
    #[error("larp's SHA256SUMS.txt at {url} has a row for {name} that is not a SHA-256")]
    SumsBadHash { url: String, name: String },
    #[error(
        "larp's SHA256SUMS.txt at {url} gives {expected} for {name}, but the file has SHA-256 {found}"
    )]
    SumsMismatch {
        url: String,
        name: String,
        expected: String,
        found: String,
    },
    #[error(
        "the list names a next_key and needs --signing-key <PUBLIC_KEY> to name the handover list"
    )]
    NoSigningKey,
    #[error("--signing-key \"{0}\" is not a public key")]
    BadSigningKey(String),
    #[error(
        "--signing-key \"{given}\" is not the key that signs the new list: it needs to be {expected}"
    )]
    WrongSigningKey { given: String, expected: String },
    #[error("cannot read the signature of the list before at {path}: {source}")]
    BeforeSignatureRead { path: PathBuf, source: io::Error },
    #[error("the signature of the list before at {path} cannot be read")]
    BeforeSignatureBad { path: PathBuf },
    #[error("--signing-key \"{given}\" did not sign the list before ({path})")]
    WrongSigningKeyForBefore { given: String, path: PathBuf },
    #[error(
        "the list before has no signature at {path}; a list that names a next_key needs it to check --signing-key"
    )]
    BeforeUnsigned { path: PathBuf },
    #[error(
        "{other} serves another file than {first}: a launcher that falls back to it would refuse the file"
    )]
    AddressesDiffer { first: String, other: String },
    #[error("cannot ask {address} for the list the launchers take: {detail}")]
    HostRead { address: String, detail: String },
    /// Its reason stays out: a host is not trusted with text for the maker's terminal.
    #[error("the list at {address} is not one the launcher of today reads")]
    HostRefused { address: String },
    #[error(
        "{address} serves serial {served} already, and a launcher that took it refuses serial {serial}: pass --before with that list and its .minisig beside it"
    )]
    HostNewer {
        address: String,
        served: u64,
        serial: u64,
    },
    #[error("cannot write {}: {source}", .path.display())]
    Write { path: PathBuf, source: io::Error },
    #[error("network setup failed: {0}")]
    Network(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Launcher,
    Larp,
    Component(&'static str),
    Mod,
}

#[derive(Debug, Clone)]
struct Download {
    pointer: String,
    part: Part,
    addresses: Vec<String>,
}

pub(crate) fn run(options: &Options) -> Result<String, Failure> {
    let remote = Http::new().map_err(Failure::Network)?;
    run_with(options, &remote)
}

pub(crate) fn run_with(options: &Options, remote: &dyn Remote) -> Result<String, Failure> {
    let out = std::path::absolute(&options.out).map_err(|source| Failure::Write {
        path: options.out.clone(),
        source,
    })?;
    let key_path = std::path::absolute(&options.key).map_err(|source| Failure::Write {
        path: options.key.clone(),
        source,
    })?;
    let draft_text = fs::read_to_string(&options.draft).map_err(|source| Failure::DraftRead {
        path: options.draft.clone(),
        source,
    })?;
    let mut root: Value =
        serde_json::from_str(&draft_text).map_err(|error| Failure::DraftJson(error.to_string()))?;
    let Some(object) = root.as_object_mut() else {
        return Err(Failure::DraftNotObject);
    };
    if object.contains_key("serial") {
        return Err(Failure::DraftSerial);
    }

    let (before_text, before_label, before_path) = read_before(options, &out)?;
    let before_list = read_list(&before_text).map_err(|refused| Failure::BeforeRefused {
        place: before_label.clone(),
        refused,
    })?;
    let before_json: Value = serde_json::from_str(&before_text)
        .map_err(|error| Failure::BeforeJson(error.to_string()))?;
    let before_next_key = before_json
        .get("next_key")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let serial = before_list
        .serial
        .checked_add(1)
        .ok_or(Failure::SerialFull)?;
    if let Some(object) = root.as_object_mut() {
        object.insert("serial".to_owned(), json!(serial));
    }

    let pointers = file_pointers(&root);
    for (pointer, _) in &pointers {
        let Some(file) = root.pointer_mut(pointer).and_then(Value::as_object_mut) else {
            return Err(Failure::Draft(format!("{pointer} is not an object")));
        };
        file.insert("size".to_owned(), json!(1));
        file.insert("sha256".to_owned(), json!("0".repeat(64)));
    }

    let provisional = serde_json::to_string(&root)
        .map_err(|error| Failure::Draft(format!("cannot write the draft as JSON: {error}")))?;
    if provisional.len() > MAX_LIST {
        return Err(Failure::TooLarge {
            size: provisional.len(),
            limit: MAX_LIST,
        });
    }
    let list = accepted(&provisional)?;
    if list.stale_after <= list.date {
        return Err(Failure::Stale {
            date: date_text(list.date),
            stale: date_text(list.stale_after),
        });
    }
    let hosts = effective_hosts(&list, &before_list);

    let draft_next_key = root
        .get("next_key")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let handover_name = if draft_next_key.is_empty() {
        None
    } else {
        let Some(key_text) = options.signing_key.as_deref() else {
            return Err(Failure::NoSigningKey);
        };
        if PublicKey::from_base64(key_text).is_err() {
            return Err(Failure::BadSigningKey(key_text.to_owned()));
        }
        let name = handover_file(key_text)
            .map_err(|_wrong| Failure::BadSigningKey(key_text.to_owned()))?;
        let expected = if before_next_key.is_empty() {
            before_path.is_none().then_some(READ_KEY)
        } else {
            Some(before_next_key.as_str())
        };
        if let Some(expected) = expected {
            if key_text != expected {
                return Err(Failure::WrongSigningKey {
                    given: key_text.to_owned(),
                    expected: expected.to_owned(),
                });
            }
        } else if let Some(path) = &before_path {
            let signature_path = minisig_path(path);
            match fs::read(&signature_path) {
                Ok(bytes) => verify_before(&before_text, &bytes, key_text, &signature_path)?,
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    return Err(Failure::BeforeUnsigned {
                        path: signature_path,
                    });
                }
                Err(source) => {
                    return Err(Failure::BeforeSignatureRead {
                        path: signature_path,
                        source,
                    });
                }
            }
        }
        Some(name)
    };

    check_hosts(serial, &hosts, remote)?;
    let entries = download_entries(&root, &pointers)?;
    let mut cache: HashMap<String, Result<Fetched, String>> = HashMap::new();
    let mut larp_files: Vec<(Vec<String>, Fetched)> = Vec::new();
    for entry in &entries {
        let (fetched, served) = measure(entry, remote, &mut cache)?;
        let Some(file) = root
            .pointer_mut(&entry.pointer)
            .and_then(Value::as_object_mut)
        else {
            return Err(Failure::Draft(format!(
                "{} is not an object",
                entry.pointer
            )));
        };
        file.insert("size".to_owned(), json!(fetched.size));
        file.insert("sha256".to_owned(), json!(fetched.sha256.to_string()));
        if entry.part == Part::Larp {
            larp_files.push((served, fetched));
        }
    }

    let mut sums_cache: HashMap<String, Result<String, String>> = HashMap::new();
    for (served, fetched) in &larp_files {
        check_larp_sums(served, fetched, remote, &mut sums_cache)?;
    }

    let mut text = serde_json::to_string_pretty(&root)
        .map_err(|error| Failure::Draft(format!("cannot write the list as JSON: {error}")))?;
    text.push('\n');
    if text.len() > MAX_LIST {
        return Err(Failure::TooLarge {
            size: text.len(),
            limit: MAX_LIST,
        });
    }
    let new_list = accepted(&text)?;

    let list_path = out.join("sixstar.json");
    let handover_path = handover_name.as_ref().map(|name| out.join(name));
    if let Some(path) = &handover_path {
        write_atomic(path, text.as_bytes())?;
    }
    write_atomic(&list_path, text.as_bytes())?;

    let changed = report::changes(&before_list, &before_next_key, &new_list, &draft_next_key);
    Ok(report::render(
        &before_label,
        &changed,
        &hosts,
        &list_path,
        handover_path.as_deref(),
        serial,
        &key_path,
    ))
}

/// The hosts the new list is read from: its own, else those before it, else the four built-in ones.
fn effective_hosts(after: &List, before: &List) -> Vec<String> {
    if !after.hosts.is_empty() {
        after.hosts.clone()
    } else if !before.hosts.is_empty() {
        before.hosts.clone()
    } else {
        report::DEFAULT_HOSTS.map(str::to_owned).to_vec()
    }
}

/// The text, the label and the path of the list before; `None` when it is the built-in list.
fn read_before(
    options: &Options,
    out: &Path,
) -> Result<(String, String, Option<PathBuf>), Failure> {
    if let Some(path) = &options.before {
        let text = fs::read_to_string(path).map_err(|source| Failure::BeforeRead {
            path: path.clone(),
            source,
        })?;
        return Ok((text, path.display().to_string(), Some(path.clone())));
    }
    let candidate = out.join("sixstar.json");
    match fs::read_to_string(&candidate) {
        Ok(text) => Ok((text, candidate.display().to_string(), Some(candidate))),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Ok((BUILT_IN.to_owned(), "the built-in list".to_owned(), None))
        }
        Err(source) => Err(Failure::BeforeRead {
            path: candidate,
            source,
        }),
    }
}

fn minisig_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    path.with_file_name(format!("{name}.minisig"))
}

fn verify_before(
    list: &str,
    signature: &[u8],
    key_text: &str,
    signature_path: &Path,
) -> Result<(), Failure> {
    let public = PublicKey::from_base64(key_text)
        .map_err(|_wrong| Failure::BadSigningKey(key_text.to_owned()))?;
    let signature = std::str::from_utf8(signature)
        .ok()
        .and_then(|text| minisign_verify::Signature::decode(text).ok())
        .ok_or_else(|| Failure::BeforeSignatureBad {
            path: signature_path.to_owned(),
        })?;
    public
        .verify(list.as_bytes(), &signature, false)
        .map_err(|_wrong| Failure::WrongSigningKeyForBefore {
            given: key_text.to_owned(),
            path: signature_path.to_owned(),
        })
}

fn accepted(text: &str) -> Result<List, Failure> {
    let list = read_list(text).map_err(Failure::Refused)?;
    if !list.left_out.is_empty() {
        let reasons: Vec<String> = list.left_out.iter().map(ToString::to_string).collect();
        return Err(Failure::LeftOut(reasons.join("\n")));
    }
    Ok(list)
}

fn read_list(text: &str) -> Result<List, Refused> {
    Lists::open_from(Path::new(NOWHERE), READ_KEY, text).map(|lists| lists.current().clone())
}

/// A build names no file: its maker's newest release decides them, so none is measured here.
fn file_pointers(root: &Value) -> Vec<(String, Part)> {
    let mut found = Vec::new();
    let Some(object) = root.as_object() else {
        return found;
    };
    if let Some(files) = object
        .get("launcher")
        .and_then(|launcher| launcher.get("files"))
        .and_then(Value::as_array)
    {
        for (index, item) in files.iter().enumerate() {
            if item.get("file").is_some_and(Value::is_object) {
                found.push((format!("/launcher/files/{index}/file"), Part::Launcher));
            }
        }
    }
    if let Some(larps) = object.get("larp").and_then(Value::as_array) {
        for (index, item) in larps.iter().enumerate() {
            if item.get("file").is_some_and(Value::is_object) {
                found.push((format!("/larp/{index}/file"), Part::Larp));
            }
        }
    }
    for name in ["proton", "umu", "sdl3", "d3dcompiler"] {
        if let Some(files) = object
            .get(name)
            .and_then(|part| part.get("files"))
            .and_then(Value::as_array)
        {
            for (index, item) in files.iter().enumerate() {
                if item.is_object() {
                    found.push((format!("/{name}/files/{index}"), Part::Component(name)));
                }
            }
        }
    }
    if let Some(mods) = object.get("mods").and_then(Value::as_array) {
        for (place, entry) in mods.iter().enumerate() {
            let Some(files) = entry.get("files").and_then(Value::as_array) else {
                continue;
            };
            for (index, item) in files.iter().enumerate() {
                if item.is_object() {
                    found.push((format!("/mods/{place}/files/{index}"), Part::Mod));
                }
            }
        }
    }
    found
}

fn download_entries(root: &Value, pointers: &[(String, Part)]) -> Result<Vec<Download>, Failure> {
    let mut entries = Vec::new();
    for (pointer, part) in pointers {
        let Some(file) = root.pointer(pointer).and_then(Value::as_object) else {
            return Err(Failure::Draft(format!("{pointer} is not an object")));
        };
        let Some(values) = file.get("addresses").and_then(Value::as_array) else {
            return Err(Failure::Draft(format!("{pointer} has no addresses")));
        };
        let mut addresses = Vec::new();
        for value in values {
            let Some(address) = value.as_str() else {
                return Err(Failure::Draft(format!(
                    "{pointer} has an address that is not text"
                )));
            };
            addresses.push(address.to_owned());
        }
        entries.push(Download {
            pointer: pointer.clone(),
            part: *part,
            addresses,
        });
    }
    Ok(entries)
}

/// Refuses a serial that the list the launchers take from the hosts has already: a launcher that
/// took that list refuses this one.
fn check_hosts(serial: u64, hosts: &[String], remote: &dyn Remote) -> Result<(), Failure> {
    for host in hosts {
        let address = format!("{host}sixstar.json");
        let served = remote
            .served(&address)
            .map_err(|detail| Failure::HostRead {
                address: address.clone(),
                detail,
            })?;
        let Some(text) = served else {
            continue;
        };
        let list = read_list(&text).map_err(|_unreadable| Failure::HostRefused {
            address: address.clone(),
        })?;
        if list.serial >= serial {
            return Err(Failure::HostNewer {
                address,
                served: list.serial,
                serial,
            });
        }
    }
    Ok(())
}

/// The file from every address of the entry: the first that answers gives its size and SHA-256,
/// and each other that answers has to bring the same file, because the launcher falls back to it.
/// The addresses that answered come back with the file.
fn measure(
    entry: &Download,
    remote: &dyn Remote,
    cache: &mut HashMap<String, Result<Fetched, String>>,
) -> Result<(Fetched, Vec<String>), Failure> {
    let mut attempts = Vec::new();
    let mut measured: Option<Fetched> = None;
    let mut served = Vec::new();
    for address in &entry.addresses {
        let outcome = match cache.get(address) {
            Some(cached) => cached.clone(),
            None => {
                let result = remote.fetch(address);
                cache.insert(address.clone(), result.clone());
                result
            }
        };
        let fetched = match outcome {
            Ok(fetched) => fetched,
            Err(detail) => {
                attempts.push(format!("{address}: {detail}"));
                continue;
            }
        };
        served.push(address.clone());
        match &measured {
            None => measured = Some(fetched),
            Some(first) if first.size == fetched.size && first.sha256 == fetched.sha256 => {}
            Some(first) => {
                return Err(Failure::AddressesDiffer {
                    first: first.address.clone(),
                    other: address.clone(),
                });
            }
        }
    }
    if let Some(fetched) = measured {
        return Ok((fetched, served));
    }
    let what = entry
        .addresses
        .first()
        .and_then(|address| address.rsplit('/').next())
        .unwrap_or_else(|| part_label(entry.part))
        .to_owned();
    let detail = if attempts.is_empty() {
        "it has no address".to_owned()
    } else {
        attempts.join("; ")
    };
    Err(Failure::Download { what, detail })
}

fn part_label(part: Part) -> &'static str {
    match part {
        Part::Launcher => "the launcher file",
        Part::Larp => "a larp file",
        Part::Component(name) => name,
        Part::Mod => "a mod file",
    }
}

fn check_larp_sums(
    addresses: &[String],
    fetched: &Fetched,
    remote: &dyn Remote,
    cache: &mut HashMap<String, Result<String, String>>,
) -> Result<(), Failure> {
    let asset = fetched
        .address
        .rsplit('/')
        .next()
        .unwrap_or(&fetched.address)
        .to_owned();
    let urls = sums_urls(fetched, addresses);
    let mut failures = Vec::new();
    let mut missing_row = None;
    for url in &urls {
        let text = match cache.get(url) {
            Some(cached) => cached.clone(),
            None => {
                let result = remote.text(url);
                cache.insert(url.clone(), result.clone());
                result
            }
        };
        let text = match text {
            Ok(text) => text,
            Err(detail) => {
                failures.push(format!("{url}: {detail}"));
                continue;
            }
        };
        let found = fetched.sha256.to_string();
        match sums_row(&text, &asset) {
            SumsRow::Hash(expected) if expected.eq_ignore_ascii_case(&found) => return Ok(()),
            SumsRow::Hash(expected) => {
                return Err(Failure::SumsMismatch {
                    url: url.clone(),
                    name: asset,
                    expected: expected.to_owned(),
                    found,
                });
            }
            SumsRow::Bad => {
                return Err(Failure::SumsBadHash {
                    url: url.clone(),
                    name: asset,
                });
            }
            SumsRow::Missing => {
                if missing_row.is_none() {
                    missing_row = Some(url.clone());
                }
            }
        }
    }
    if let Some(url) = missing_row {
        return Err(Failure::SumsMissing { url, name: asset });
    }
    Err(Failure::SumsRead {
        url: urls.join(", "),
        detail: if failures.is_empty() {
            "no address gave one".to_owned()
        } else {
            failures.join("; ")
        },
    })
}

fn sums_urls(fetched: &Fetched, addresses: &[String]) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    for address in std::iter::once(&fetched.address).chain(addresses) {
        if let Some((folder, _)) = address.rsplit_once('/') {
            let url = format!("{folder}/SHA256SUMS.txt");
            if !urls.contains(&url) {
                urls.push(url);
            }
        }
    }
    urls
}

enum SumsRow<'a> {
    Missing,
    Hash(&'a str),
    Bad,
}

fn sums_row<'a>(text: &'a str, asset: &str) -> SumsRow<'a> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(index) = line.find(char::is_whitespace) else {
            continue;
        };
        let hash = &line[..index];
        let rest = line[index..].trim_start();
        let name = rest.strip_prefix('*').unwrap_or(rest).trim_end();
        if name == asset {
            return if hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                SumsRow::Hash(hash)
            } else {
                SumsRow::Bad
            };
        }
    }
    SumsRow::Missing
}

fn date_text(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

/// The name under which a host keeps the list that hands over from `key` to the next one, as
/// `src/engine/update/ask.rs` names it: the key number from the public key, 16 capital hex digits.
pub(crate) fn handover_file(key: &str) -> Result<String, Failure> {
    let wrong = || Failure::BadSigningKey(key.to_owned());
    let mut bytes = Vec::with_capacity(12);
    let (mut bits, mut held) = (0_u32, 0_u32);
    for letter in key.bytes().take(16) {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(wrong()),
        };
        bits = ((bits << 6) | u32::from(value)) & 0xff_ffff;
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push(u8::try_from((bits >> held) & 0xff).map_err(|_wrong| wrong())?);
        }
    }
    let Some(slice) = bytes.get(2..10) else {
        return Err(wrong());
    };
    let Ok(number) = <[u8; 8]>::try_from(slice) else {
        return Err(wrong());
    };
    let number = u64::from_le_bytes(number);
    Ok(format!("sixstar-key-{number:016X}.json"))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent).map_err(|source| Failure::Write {
            path: path.to_owned(),
            source,
        })?;
    }
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let mut attempt = 0_u32;
    let (temporary, mut file) = loop {
        let temporary = parent.join(format!(".{name}.{}.{attempt}.tmp", std::process::id()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists && attempt < 1000 => {
                attempt += 1;
            }
            Err(source) => {
                return Err(Failure::Write {
                    path: temporary,
                    source,
                });
            }
        }
    };
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&temporary, path));
    if let Err(source) = result {
        if let Err(_left) = fs::remove_file(&temporary) {}
        return Err(Failure::Write {
            path: path.to_owned(),
            source,
        });
    }
    Ok(())
}
