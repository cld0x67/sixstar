//! Fixture Steam folders, a binary VDF writer and an independent reader for the tests.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sixstar::engine::steam::{Places, Root};
use tempfile::TempDir;

pub(crate) const LAUNCHER: &str = "/opt/SixStar.AppImage";
pub(crate) const LAUNCHER_MOVED: &str = "/games/SixStar.AppImage";
/// CRC-32 of the quoted path `/opt/SixStar.AppImage` plus `SixStar`, high bit set: `0xde24eec6`.
pub(crate) const LAUNCHER_APPID: u32 = 0xDE24_EEC6;
pub(crate) const ICON: &[u8] = include_bytes!("../../assets/icon-256.png");
#[cfg_attr(
    not(target_os = "linux"),
    expect(dead_code, reason = "used by the Linux-only tests")
)]
pub(crate) const FLATPAK_DIR: &str = ".var/app/com.valvesoftware.Steam";

/// A fixture computer of the test's own: a home folder and a system root.
pub(crate) struct Home {
    _folder: TempDir,
    pub(crate) base: PathBuf,
    pub(crate) home: PathBuf,
    pub(crate) root: PathBuf,
    pub(crate) config: PathBuf,
}

impl Home {
    pub(crate) fn new() -> Self {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let base = folder.path().to_path_buf();
        let home = base.join("home");
        let root = base.join("root");
        let config = home.join(".config/sixstar");
        fs::create_dir_all(&home).expect("home");
        fs::create_dir_all(&root).expect("root");
        Self {
            _folder: folder,
            base,
            home,
            root,
            config,
        }
    }

    pub(crate) fn places(&self) -> Places {
        self.places_with_launcher(LAUNCHER)
    }

    pub(crate) fn places_with_launcher(&self, launcher: &str) -> Places {
        Places {
            home: self.home.clone(),
            data_home: None,
            root: self.root.clone(),
            config: self.config.clone(),
            launcher: PathBuf::from(launcher),
        }
    }

    pub(crate) fn native_root(&self) -> PathBuf {
        self.home.join(".local/share/Steam")
    }

    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "used by the Linux-only tests")
    )]
    pub(crate) fn flatpak_root(&self) -> PathBuf {
        self.home.join(FLATPAK_DIR).join(".local/share/Steam")
    }

    /// The config folder of a Steam user below `root`, made if missing.
    pub(crate) fn user_config(&self, root: &Path, id: &str) -> PathBuf {
        let config = root.join("userdata").join(id).join("config");
        fs::create_dir_all(&config).expect("user config folder");
        config
    }

    pub(crate) fn shortcuts_path(&self, root: &Path, id: &str) -> PathBuf {
        root.join("userdata").join(id).join("config/shortcuts.vdf")
    }
}

pub(crate) fn native(root: &Path) -> Root {
    Root {
        path: root.to_owned(),
        flatpak: false,
    }
}

#[cfg_attr(
    not(target_os = "linux"),
    expect(dead_code, reason = "used by the Linux-only tests")
)]
pub(crate) fn flatpak(root: &Path) -> Root {
    Root {
        path: root.to_owned(),
        flatpak: true,
    }
}

pub(crate) fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent folder");
    }
    fs::write(path, bytes).expect("write file");
}

pub(crate) fn set_read_only(path: &Path, read_only: bool) {
    let mut permissions = fs::metadata(path).expect("metadata").permissions();
    permissions.set_readonly(read_only);
    fs::set_permissions(path, permissions).expect("permissions");
}

/// Every entry below `root`: a folder as `None`, a file as its bytes, a link as its target.
pub(crate) fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut result = BTreeMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(&folder).expect("list folder") {
            let path = entry.expect("entry").path();
            let relative = path.strip_prefix(root).expect("relative").to_owned();
            let meta = fs::symlink_metadata(&path).expect("metadata");
            if meta.is_dir() {
                result.insert(relative, None);
                todo.push(path);
            } else if meta.file_type().is_symlink() {
                let target = fs::read_link(&path).expect("link target");
                result.insert(
                    relative,
                    Some(target.to_string_lossy().into_owned().into_bytes()),
                );
            } else {
                result.insert(relative, Some(fs::read(&path).expect("read file")));
            }
        }
    }
    result
}

pub(crate) fn wait_for(patience: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < patience {
        if ready() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    ready()
}

// ------------------------------------------------------------------ binary VDF writer

pub(crate) fn int(key: &str, value: u32) -> Vec<u8> {
    let mut out = vec![0x02];
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    out.extend_from_slice(&value.to_le_bytes());
    out
}

pub(crate) fn text(key: &str, value: &str) -> Vec<u8> {
    let mut out = vec![0x01];
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    out.extend_from_slice(value.as_bytes());
    out.push(0);
    out
}

pub(crate) fn float(key: &str, value: f32) -> Vec<u8> {
    let mut out = vec![0x03];
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    out.extend_from_slice(&value.to_le_bytes());
    out
}

pub(crate) fn big(key: &str, value: u64) -> Vec<u8> {
    let mut out = vec![0x07];
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    out.extend_from_slice(&value.to_le_bytes());
    out
}

pub(crate) fn map(key: &str, fields: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0x00];
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    for field in fields {
        out.extend_from_slice(field);
    }
    out.push(0x08);
    out
}

pub(crate) fn entry(key: &str, fields: &[Vec<u8>]) -> Vec<u8> {
    map(key, fields)
}

pub(crate) fn shortcuts(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"\x00shortcuts\x00".to_vec();
    for entry in entries {
        out.extend_from_slice(entry);
    }
    out.extend_from_slice(&[0x08, 0x08]);
    out
}

/// One entry as Steam writes one, with the given fields.
pub(crate) fn real_entry(key: &str, app_name: &str, exe: &str, launch: &str) -> Vec<u8> {
    entry(
        key,
        &[
            int("appid", 0x9000_0001),
            text("AppName", app_name),
            text("Exe", &format!("\"{exe}\"")),
            text("StartDir", "\"/old\""),
            text("icon", ""),
            text("ShortcutPath", ""),
            text("LaunchOptions", launch),
            int("IsHidden", 0),
            int("AllowDesktopConfig", 1),
            int("AllowOverlay", 1),
            int("OpenVR", 0),
            int("Devkit", 0),
            text("DevkitGameID", ""),
            int("DevkitOverrideAppID", 0),
            int("LastPlayTime", 0),
            text("FlatpakAppID", ""),
            map("tags", &[]),
        ],
    )
}

// ------------------------------------------------------------------ independent binary VDF reader

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Text(String),
    Int(u32),
    Float(f32),
    Big(u64),
    Map(Vec<(String, Self)>),
}

#[derive(Debug, Clone)]
pub(crate) struct Parsed {
    pub(crate) key: String,
    pub(crate) raw: Vec<u8>,
    pub(crate) fields: Vec<(String, Value)>,
}

impl Parsed {
    pub(crate) fn value(&self, name: &str) -> Option<&Value> {
        self.fields
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        match self.value(name)? {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn int(&self, name: &str) -> Option<u32> {
        match self.value(name)? {
            Value::Int(number) => Some(*number),
            _ => None,
        }
    }

    pub(crate) fn tag_count(&self) -> Option<usize> {
        match self.value("tags")? {
            Value::Map(tags) => Some(tags.len()),
            _ => None,
        }
    }
}

pub(crate) fn parse_shortcuts(bytes: &[u8]) -> Vec<Parsed> {
    let header = b"\x00shortcuts\x00";
    assert!(
        bytes.starts_with(header),
        "the file opens with the shortcuts map"
    );
    let mut pos = header.len();
    let mut entries = Vec::new();
    loop {
        let start = pos;
        let kind = bytes[pos];
        pos += 1;
        if kind == 0x08 {
            assert_eq!(bytes.get(pos), Some(&0x08), "the top-level map closes");
            assert_eq!(pos + 1, bytes.len(), "nothing follows the top-level map");
            return entries;
        }
        assert_eq!(kind, 0x00, "an entry is a map");
        let (key, next) = read_text(bytes, pos);
        pos = next;
        let (fields, end) = parse_fields(bytes, pos);
        entries.push(Parsed {
            key,
            raw: bytes[start..end].to_vec(),
            fields,
        });
        pos = end;
    }
}

fn parse_fields(bytes: &[u8], mut pos: usize) -> (Vec<(String, Value)>, usize) {
    let mut fields = Vec::new();
    loop {
        let kind = bytes[pos];
        pos += 1;
        if kind == 0x08 {
            return (fields, pos);
        }
        let (key, next) = read_text(bytes, pos);
        pos = next;
        let value = match kind {
            0x00 => {
                let (nested, end) = parse_fields(bytes, pos);
                pos = end;
                Value::Map(nested)
            }
            0x01 => {
                let (value, end) = read_text(bytes, pos);
                pos = end;
                Value::Text(value)
            }
            0x02 => {
                let value = u32::from_le_bytes(bytes[pos..pos + 4].try_into().expect("four bytes"));
                pos += 4;
                Value::Int(value)
            }
            0x03 => {
                let value = f32::from_le_bytes(bytes[pos..pos + 4].try_into().expect("four bytes"));
                pos += 4;
                Value::Float(value)
            }
            0x07 => {
                let value =
                    u64::from_le_bytes(bytes[pos..pos + 8].try_into().expect("eight bytes"));
                pos += 8;
                Value::Big(value)
            }
            other => panic!("unexpected value type {other:#x} at {pos}"),
        };
        fields.push((key, value));
    }
}

fn read_text(bytes: &[u8], pos: usize) -> (String, usize) {
    let end = bytes[pos..]
        .iter()
        .position(|&byte| byte == 0)
        .map(|offset| pos + offset)
        .expect("NUL terminator");
    (
        String::from_utf8(bytes[pos..end].to_vec()).expect("UTF-8 text"),
        end + 1,
    )
}

/// The one entry of a fixture file, read back.
pub(crate) fn one_entry(path: &Path) -> Parsed {
    let bytes = fs::read(path).expect("read shortcuts file");
    let mut entries = parse_shortcuts(&bytes);
    assert_eq!(entries.len(), 1, "exactly one entry");
    entries.remove(0)
}
