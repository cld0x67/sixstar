//! The table of the places where other ports keep their files, and the look for them.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::sources::{ModsFolder, StateKind};
use crate::engine::find;
use crate::engine::state::Settings;

/// The folders the look reads this computer's places from, handed in so a test makes its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Homes {
    /// The person's home folder.
    pub home: PathBuf,
    /// Downloads, Desktop and Documents, in that order.
    pub dirs: [PathBuf; 3],
    /// Windows `%APPDATA%`, else `$XDG_CONFIG_HOME`.
    pub config: PathBuf,
    #[cfg(windows)]
    pub local: PathBuf,
    #[cfg(target_os = "linux")]
    pub data: PathBuf,
    #[cfg(target_os = "linux")]
    pub cache: PathBuf,
}

/// The person's Downloads, Desktop and Documents from `user-dirs.dirs`, else below `home`.
#[cfg(target_os = "linux")]
pub(super) fn user_dirs(home: &Path, config: &Path) -> [PathBuf; 3] {
    let mut dirs = [
        home.join("Downloads"),
        home.join("Desktop"),
        home.join("Documents"),
    ];
    let keys = ["XDG_DOWNLOAD_DIR", "XDG_DESKTOP_DIR", "XDG_DOCUMENTS_DIR"];
    let text = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let Some(index) = keys.iter().position(|name| *name == key.trim()) else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        let rest = value
            .strip_prefix("$HOME")
            .filter(|r| r.is_empty() || r.starts_with('/'));
        dirs[index] = match rest {
            Some(rest) => home.join(rest.trim_start_matches('/')),
            None if Path::new(value).is_absolute() => PathBuf::from(value),
            None => continue,
        };
    }
    dirs
}

impl Homes {
    /// The homes of this computer, from its environment; `None` when one it needs is missing or
    /// relative.
    pub fn from_environment() -> Option<Self> {
        let path = |name: &str| {
            env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        #[cfg(target_os = "linux")]
        {
            let home = path("HOME")?;
            let base = |name: &str, under: &str| path(name).unwrap_or_else(|| home.join(under));
            let config = base("XDG_CONFIG_HOME", ".config");
            let dirs = user_dirs(&home, &config);
            Some(Self {
                data: base("XDG_DATA_HOME", ".local/share"),
                cache: base("XDG_CACHE_HOME", ".cache"),
                config,
                home,
                dirs,
            })
        }
        #[cfg(windows)]
        {
            let home = path("USERPROFILE")?;
            Some(Self {
                dirs: crate::windows::user_dirs(&home),
                home,
                config: path("APPDATA")?,
                local: path("LOCALAPPDATA")?,
            })
        }
    }

    /// The root of the table's `d` paths: `%LOCALAPPDATA%`, else `$XDG_DATA_HOME`.
    #[cfg(target_os = "linux")]
    fn root_data(&self) -> &Path {
        &self.data
    }

    #[cfg(windows)]
    fn root_data(&self) -> &Path {
        &self.local
    }

    /// The folder SixStar keeps its data in when the settings name none, and its settings folder.
    pub(super) fn sixstar(&self) -> [PathBuf; 2] {
        [
            self.root_data().join("sixstar"),
            self.config.join("sixstar"),
        ]
    }
}

/// Which row of the places table a source is, kept for the clean-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Program {
    Larp,
    Vodka,
    VodkaRdna,
    Tequila,
    Victory,
    Gimzzy,
    Suspect,
    Darner,
    FoxHound,
    Americas,
    Lmb,
    /// A port folder named by no program file of the table: it goes by its folder's name.
    Folder,
}

/// Each program's name in the card and the list.
const NAMES: &[(Program, &str)] = &[
    (Program::Larp, "larp"),
    (Program::Vodka, "Vodka Continued"),
    (Program::VodkaRdna, "VODKA-RDNA"),
    (Program::Tequila, "Tequila"),
    (Program::Victory, "VIctory"),
    (Program::Gimzzy, "Gimzzy Larp"),
    (Program::Suspect, "Suspect"),
    (Program::Darner, "Darner"),
    (Program::FoxHound, "FoxHound"),
    (Program::Americas, "Americas Launcher"),
    (Program::Lmb, "Larp More Better"),
    (Program::Folder, ""),
];

impl Program {
    /// The name the card and the list write for this program.
    pub(super) fn display(self) -> &'static str {
        NAMES
            .iter()
            .find_map(|(program, name)| (*program == self).then_some(*name))
            .unwrap_or("")
    }

    /// Whether the title folder may keep other players' saves in `profiles`.
    pub(super) fn profiles(self) -> bool {
        matches!(self, Self::Tequila | Self::Victory)
    }
}

/// The files directly in a port folder that name its program (`theirs.md`), in the order the
/// names win.
const NAMED_BY: &[(Program, &[&str])] = &[
    (Program::Lmb, &["lmb.toml"]),
    (
        Program::Vodka,
        &["vodka-continued.exe", "vodka-continued-launcher.exe"],
    ),
    (Program::VodkaRdna, &["vodka.exe", "vodka-launcher.exe"]),
    (Program::Tequila, &["tequila.exe", "tequila-launcher.exe"]),
    (
        Program::Suspect,
        &[
            "suspect-classic.exe",
            "suspect-native.exe",
            "VIctory-Suspect-Launcher.exe",
            "Suspect-Launcher.exe",
        ],
    ),
    (Program::Gimzzy, &["GimzzyLarp.exe", "Gimzzy Launcher.exe"]),
    (
        Program::Victory,
        &["victory-amd.exe", "VIctory-Bogdy-Launcher.exe"],
    ),
    (Program::Larp, &["bin/larp.exe"]),
];

/// One place another port's files were found in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The port's name, or the port folder's own name.
    pub name: String,
    pub program: Program,
    /// The resolved data folder.
    pub data: PathBuf,
    /// The port folder, when the person unpacked one or a settings file named it.
    pub port: Option<PathBuf>,
    /// The resolved title folder.
    pub title: PathBuf,
    pub title_id: u32,
}

/// A saves folder of a place and its storage: the title's own, or a player's profile.
pub(super) struct SavePlace {
    pub saves: PathBuf,
    pub storage: Option<PathBuf>,
    pub player: Option<String>,
}

/// The game folder and exe one place's settings file names.
#[derive(Clone)]
pub(super) struct Game {
    pub folder: PathBuf,
    pub exe: PathBuf,
}

/// A game named by one program's settings file, whether or not that program has a place.
pub(super) struct NamedGame {
    pub program: Program,
    pub game: Game,
}

/// One place as the look found it, before its rows are made.
pub(super) struct Found {
    pub place: Place,
    pub saves: Vec<SavePlace>,
    pub mods: Vec<ModsFolder>,
}

/// The largest settings file read, and how many folders of Downloads, Desktop, Documents and
/// beside the game are looked at.
const LIMIT: u64 = 1 << 20;
const LOOKED: usize = 300;

/// One row of the fixed places of the table: its program, its data and mods folders, and its
/// settings file. A path starts with the root it lies under (`h` home, `c` `%APPDATA%` /
/// `$XDG_CONFIG_HOME`, `d` `%LOCALAPPDATA%` / `$XDG_DATA_HOME`, `@Suspect` Suspect's home), and a
/// `*` stands for each folder directly in the folder before it.
type Row = (
    Program,
    &'static [&'static str],
    &'static [&'static str],
    Option<&'static str>,
);

/// The fixed places of the table on this system, in its order. A new port is one line here and
/// its settings keys in [`config`].
#[cfg(target_os = "linux")]
pub(super) const ROWS: &[Row] = &[
    (
        Program::Larp,
        &["d:larp/data"],
        &["d:larp/pfx/drive_c/users/*/AppData/Local/larp/mods"],
        None,
    ),
    (
        Program::Vodka,
        &["d:vodka/data"],
        &[],
        Some("c:vodka/launcher-config.json"),
    ),
    (
        Program::Victory,
        &["d:VIctoryBogdy/data"],
        &[],
        Some("d:VIctoryBogdy/launcher/config.json"),
    ),
    (
        Program::Suspect,
        &["d:Suspect/data"],
        &["d:Suspect/mods"],
        None,
    ),
];

#[cfg(windows)]
pub(super) const ROWS: &[Row] = &[
    (
        Program::Larp,
        &["d:larp/data"],
        &[],
        Some("d:LarpCity Launcher/config.json"),
    ),
    (
        Program::Vodka,
        &["c:app.skuza.vodka/data", "d:VodkaContinued/Native/data"],
        &["d:VodkaContinued/Native/mods"],
        Some("c:app.skuza.vodka/launcher-config.json"),
    ),
    (
        Program::VodkaRdna,
        &["c:app.vglalala.vodka-rdna/data"],
        &[],
        Some("c:app.vglalala.vodka-rdna/launcher-config.json"),
    ),
    (
        Program::Tequila,
        &["c:app.tequila.launcher/data"],
        &[],
        Some("c:app.tequila.launcher/launcher-config.json"),
    ),
    (
        Program::Victory,
        &[
            "d:VIctoryBogdy/data",
            "d:VIctoryBogdy-NVIDIA/nativa/data",
            "d:bogdy/data",
            "d:victory/data",
        ],
        &["d:bogdy/mods", "d:VIctoryBogdy/mods/own/*"],
        Some("d:VIctoryBogdy/launcher/config.json"),
    ),
    (
        Program::Gimzzy,
        &["c:GimzzyLarp/data"],
        &["c:GimzzyLarp/mods/local"],
        Some("c:GimzzyLarp/onboarding.json"),
    ),
    (
        Program::Suspect,
        &[
            "@Suspect/data",
            "@Suspect/native/home/data",
            "d:VIctorySuspect/data",
        ],
        &["@Suspect/mods"],
        Some("d:Suspect/home.txt"),
    ),
    (
        Program::Darner,
        &["d:darner/data"],
        &["d:darner/mods"],
        None,
    ),
    (
        Program::FoxHound,
        &["d:foxhound/data"],
        &["d:foxhound/mods"],
        None,
    ),
    (
        Program::Americas,
        &[],
        &[],
        Some("d:AmericasLauncher/config.json"),
    ),
];

#[derive(Clone, Default)]
struct Config {
    /// Folders a settings file named as data or port folders.
    ports: Vec<PathBuf>,
    game: Option<GameRef>,
    mods: Vec<PathBuf>,
    /// The saves and storage Gimzzy's `onboarding.json` names outright.
    saves: Option<PathBuf>,
    storage: Option<PathBuf>,
}

#[derive(Clone)]
enum GameRef {
    Folder(PathBuf),
    Exe(PathBuf),
}

/// Suspect's home: the folder `home.txt` names on Windows, else its usual folder.
fn suspect_home(homes: &Homes) -> PathBuf {
    #[cfg(windows)]
    {
        let text = read_all(&homes.local.join("Suspect/home.txt"))
            .and_then(|bytes| String::from_utf8(bytes).ok());
        if let Some(folder) = text.and_then(|text| local(text.trim()))
            && folder.is_dir()
        {
            return folder;
        }
        homes.local.join("Suspect")
    }
    #[cfg(target_os = "linux")]
    {
        homes.data.join("Suspect")
    }
}

/// `text` with its root expanded, and each `*` for the folders directly in the folder before it.
pub(super) fn expand(homes: &Homes, text: &str) -> Vec<PathBuf> {
    if let Some(rest) = text.strip_prefix("@Suspect/") {
        return vec![suspect_home(homes).join(rest)];
    }
    let (root, rest) = text.split_once(':').unwrap_or(("", text));
    let base = match root {
        "c" => &homes.config,
        "d" => homes.root_data(),
        _ => return Vec::new(),
    };
    rest.split('/').fold(vec![base.to_owned()], |paths, part| {
        if part != "*" {
            return paths.into_iter().map(|path| path.join(part)).collect();
        }
        paths
            .into_iter()
            .flat_map(|path| child_folders(&path))
            .collect()
    })
}

/// The folders directly in `folder`, sorted.
fn child_folders(folder: &Path) -> std::vec::IntoIter<PathBuf> {
    let mut folders: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.path())
        .collect();
    folders.sort_unstable();
    folders.into_iter()
}

fn read_all(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let within = bytes.len() as u64 <= LIMIT;
    if within && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        bytes.drain(..3);
    }
    within.then_some(bytes)
}

fn json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&read_all(path)?).ok()
}

/// The value of `key` in `value`'s object, whatever its case.
fn key<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value
        .as_object()?
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

fn nested<'a>(value: &'a Value, names: &[&str]) -> Option<&'a Value> {
    names.iter().try_fold(value, |value, name| key(value, name))
}

/// A path as another port wrote it: absolute and on a local disk.
fn local(text: &str) -> Option<PathBuf> {
    let path = PathBuf::from(text);
    (path.is_absolute() && local_disk(&path)).then_some(path)
}

#[cfg(target_os = "linux")]
fn local_disk(path: &Path) -> bool {
    // A leading `//` is a network path in POSIX's own words.
    !path.to_string_lossy().starts_with("//")
}

#[cfg(windows)]
fn local_disk(path: &Path) -> bool {
    crate::windows::local_drive(path)
}

fn folder(value: Option<&Value>) -> Option<PathBuf> {
    let path = local(value?.as_str()?)?;
    fs::metadata(&path).ok()?.is_dir().then_some(path)
}

fn file(value: Option<&Value>) -> Option<PathBuf> {
    let path = local(value?.as_str()?)?;
    fs::metadata(&path).ok()?.is_file().then_some(path)
}

/// What the settings file of `row` names, by the keys the table lists for its program.
fn config(row: &Row, homes: &Homes) -> Config {
    let mut config = Config::default();
    let Some(json) = row
        .3
        .and_then(|text| expand(homes, text).into_iter().next())
        .and_then(|path| json(&path))
    else {
        return config;
    };
    let at = |names: &[&str]| nested(&json, names);
    match row.0 {
        Program::Larp => config.ports.extend(folder(at(&["larp_root"]))),
        Program::Vodka | Program::VodkaRdna | Program::Tequila => {
            let paths = key(&json, "paths").unwrap_or(&json);
            let at = |name: &str| key(paths, name);
            config.ports.extend(folder(at("dataDir")));
            if let Some(path) = folder(at("gameDir")) {
                config.game = Some(GameRef::Folder(path));
            }
            if let Some(path) = folder(at("modsDir")) {
                config.mods.push(path);
            } else if let Some(exe) = file(at("larpExe"))
                && let Some(parent) = exe.parent()
            {
                config.mods.push(parent.join("mods"));
            }
        }
        Program::Victory => {
            if let Some(path) = folder(at(&["game_dir"])) {
                config.game = Some(GameRef::Folder(path));
            }
        }
        Program::Gimzzy => {
            config.saves = folder(at(&["locations", "Saves"]));
            config.storage = folder(at(&["locations", "Storage"]));
            config.ports.extend(folder(at(&["locations", "Data"])));
        }
        Program::Americas => {
            if let Some(path) = folder(at(&["GameFolder"])) {
                config.game = Some(GameRef::Folder(path));
            }
            if let Some(exe) = file(at(&["GameExe"])) {
                config.game = Some(GameRef::Exe(exe));
            }
            for (name, value) in json.as_object().into_iter().flatten() {
                let lower = name.to_ascii_lowercase();
                let named = lower != "gamefolder" && lower != "gameexe";
                if named && (lower.ends_with("folder") || lower.ends_with("dir")) {
                    config.ports.extend(folder(Some(value)));
                }
            }
        }
        _ => {}
    }
    config
}

/// `path` resolved once, when it is a folder or a link to one.
fn resolve(path: &Path) -> Option<PathBuf> {
    let resolved = fs::canonicalize(path).ok()?;
    #[cfg(windows)]
    let resolved = crate::engine::state::without_verbatim(resolved);
    fs::metadata(&resolved).ok()?.is_dir().then_some(resolved)
}

/// The title id a folder name of eight hexadecimal digits gives.
fn title_id(name: &str) -> Option<u32> {
    (name.len() == 8 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(name, 16).ok())
        .flatten()
}

/// The `<title>` folder of a data folder, resolved once: an eight hexadecimal digit folder that
/// holds `saves`, unless `override_saves` names the saves elsewhere.
fn title_of(
    data: &Path,
    known: Option<u32>,
    override_saves: bool,
    deadline: Instant,
) -> Option<(u32, PathBuf)> {
    #[cfg(test)]
    super::tests::pause(data);
    ready(deadline)?;
    let mut found: Vec<(u32, PathBuf)> = Vec::new();
    for entry in fs::read_dir(data).into_iter().flatten().flatten() {
        ready(deadline)?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(title_id) else {
            continue;
        };
        let Some(folder) = resolve(&entry.path()) else {
            continue;
        };
        ready(deadline)?;
        if override_saves || resolve(&folder.join("saves")).is_some() {
            found.push((id, folder));
        }
    }
    found.sort_by_key(|(id, path)| (known != Some(*id), path.clone()));
    found.into_iter().next()
}

/// What a port folder is named and which program it belongs to.
fn name_port(folder: &Path, hint: Option<Program>) -> (Program, String) {
    for (program, files) in NAMED_BY {
        if files.iter().any(|name| folder.join(name).is_file()) {
            return (*program, program.display().to_owned());
        }
    }
    if let Some(program) = hint.filter(|program| *program != Program::Folder) {
        return (program, program.display().to_owned());
    }
    let name = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    (Program::Folder, name.unwrap_or_default())
}

/// A game folder or exe a settings file names, through the same search and checks as a pick.
/// Only a search with one match names a game.
fn resolve_game(reference: &GameRef) -> Option<Game> {
    let cancel = find::Cancel::new();
    match reference {
        GameRef::Folder(folder) => {
            let find::FolderOutcome::Game { folder, exe, .. } =
                find::exe_from_folder(folder, &cancel).ok()?.outcome
            else {
                return None;
            };
            let [only] = exe.found.as_slice() else {
                return None;
            };
            Some(Game {
                folder,
                exe: only.path.clone(),
            })
        }
        GameRef::Exe(exe) => {
            let found = find::folder_from_exe(exe, &cancel).ok()?.found;
            let [only] = found.as_slice() else {
                return None;
            };
            Some(Game {
                folder: only.path.clone(),
                exe: exe.clone(),
            })
        }
    }
}

fn late(deadline: Instant) -> bool {
    Instant::now() >= deadline
}

/// Whether the look may still read a place: `None` once its deadline has passed.
fn ready(deadline: Instant) -> Option<()> {
    (!late(deadline)).then_some(())
}

/// Whether `path` is the mods folder larp itself loads under SixStar on this system.
fn machine_larp_mods(path: &Path, homes: &Homes) -> bool {
    #[cfg(windows)]
    {
        let denied = homes.local.join("larp").join("mods");
        let resolve = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        resolve(path) == resolve(&denied)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = (path, homes);
        false
    }
}

/// The places the look found: the fixed places of the table, the folders its settings files
/// point to, the folders the person picked, and the folders directly in Downloads, Desktop,
/// Documents and beside the game's folder. Two places whose saves meet are one.
pub(super) fn find_places(
    homes: &Homes,
    settings: &Settings,
    picked: &[PathBuf],
    deadline: Instant,
) -> (Vec<Found>, Vec<NamedGame>) {
    let configs: Vec<(Program, Config)> =
        ROWS.iter().map(|row| (row.0, config(row, homes))).collect();
    let games: Vec<(Program, Option<Game>)> = if settings.game_folder.is_some() || late(deadline) {
        Vec::new()
    } else {
        configs
            .iter()
            .map(|(program, config)| (*program, config.game.as_ref().and_then(resolve_game)))
            .collect()
    };
    let named: Vec<NamedGame> = games
        .iter()
        .filter_map(|(program, game)| {
            game.clone().map(|game| NamedGame {
                program: *program,
                game,
            })
        })
        .collect();
    let known = settings
        .game_folder
        .as_deref()
        .and_then(|folder| find::title_id(folder).ok());
    let sixstar: Vec<PathBuf> = homes
        .sixstar()
        .into_iter()
        .chain(settings.data_folder.clone())
        .map(|root| fs::canonicalize(&root).unwrap_or(root))
        .collect();
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    let mut keep = |item: Option<Found>| {
        if let Some(item) = item {
            keep_found(&mut found, &mut seen, &sixstar, item);
        }
    };
    for row in ROWS {
        if late(deadline) {
            return (found, named);
        }
        let config = config_of(&configs, row.0).cloned().unwrap_or_default();
        let mods: Vec<ModsFolder> = row
            .2
            .iter()
            .flat_map(|text| expand(homes, text))
            .map(|path| mods_folder(row.0, path))
            .collect();
        for data in row.1.iter().flat_map(|text| expand(homes, text)) {
            if late(deadline) {
                return (found, named);
            }
            keep(from_data(
                row.0,
                &data,
                mods.clone(),
                &config,
                known,
                deadline,
            ));
        }
    }
    for row in ROWS {
        if late(deadline) {
            return (found, named);
        }
        for port in config_of(&configs, row.0)
            .into_iter()
            .flat_map(|config| &config.ports)
        {
            if late(deadline) {
                return (found, named);
            }
            keep(from_port(
                port,
                Some(row.0),
                homes,
                &configs,
                known,
                deadline,
            ));
        }
    }
    for folder in picked {
        if late(deadline) {
            return (found, named);
        }
        keep(from_port(folder, None, homes, &configs, known, deadline));
    }
    let mut parents = homes.dirs.to_vec();
    parents.extend(
        settings
            .game_folder
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned),
    );
    for parent in parents {
        if late(deadline) {
            return (found, named);
        }
        let mut entries: Vec<PathBuf> = fs::read_dir(&parent)
            .into_iter()
            .flatten()
            .flatten()
            .take(LOOKED)
            .map(|entry| entry.path())
            .collect();
        entries.sort_unstable();
        for entry in entries {
            if late(deadline) {
                return (found, named);
            }
            keep(from_port(&entry, None, homes, &configs, known, deadline));
        }
    }
    (found, named)
}

fn config_of(configs: &[(Program, Config)], program: Program) -> Option<&Config> {
    configs
        .iter()
        .find(|(row, _)| *row == program)
        .map(|(_, config)| config)
}

fn keep_found(
    found: &mut Vec<Found>,
    seen: &mut BTreeSet<PathBuf>,
    sixstar: &[PathBuf],
    item: Found,
) {
    let inside = |path: &Path| sixstar.iter().any(|root| path.starts_with(root));
    let Some(main) = item.saves.first() else {
        return;
    };
    let port = item.place.port.as_ref();
    if inside(&item.place.data)
        || inside(&item.place.title)
        || port.is_some_and(|port| inside(port))
        || inside(&main.saves)
        || !seen.insert(main.saves.clone())
    {
        return;
    }
    found.push(item);
}

/// The mods folder `path` of `program`: its state file where its row of the table keeps one.
fn mods_folder(program: Program, path: PathBuf) -> ModsFolder {
    match program {
        Program::Gimzzy => {
            let file = path
                .parent()
                .and_then(Path::parent)
                .map(|root| root.join("local-mods.json"));
            ModsFolder::state(path, file, StateKind::Gimzzy)
        }
        Program::Victory => {
            let own = path
                .parent()
                .filter(|parent| {
                    parent
                        .file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case("own"))
                })
                .map(|own| own.join("own-mods.json"));
            match own {
                Some(file) => ModsFolder::state(path, Some(file), StateKind::Victory),
                None => ModsFolder::plain(path),
            }
        }
        _ => ModsFolder::plain(path),
    }
}

/// A place of `program`'s fixed data folder.
fn from_data(
    program: Program,
    raw: &Path,
    mods: Vec<ModsFolder>,
    config: &Config,
    known: Option<u32>,
    deadline: Instant,
) -> Option<Found> {
    ready(deadline)?;
    let data = resolve(raw)?;
    let (title_id, title) = title_of(&data, known, config.saves.is_some(), deadline)?;
    ready(deadline)?;
    let mut mods = mods;
    mods.extend(config.mods.iter().cloned().map(ModsFolder::plain));
    let main = saves_of(&title, config, deadline)?;
    let place = Place {
        name: program.display().to_owned(),
        program,
        data,
        port: None,
        title,
        title_id,
    };
    Some(Found {
        saves: saves_of_place(program, &place.title, main, deadline),
        place,
        mods,
    })
}

/// A port folder: one that holds a `<title>` in `data`, `userdata/data`, itself or one folder
/// further down with the same three. The port folder is the folder that holds them.
fn from_port(
    raw: &Path,
    hint: Option<Program>,
    homes: &Homes,
    configs: &[(Program, Config)],
    known: Option<u32>,
    deadline: Instant,
) -> Option<Found> {
    ready(deadline)?;
    let folder = resolve(raw)?;
    let mut ports = vec![folder];
    ready(deadline)?;
    ports.extend(child_folders(raw));
    for port in ports {
        ready(deadline)?;
        let Some(port) = resolve(&port) else {
            continue;
        };
        for holder in [port.join("data"), port.join("userdata/data"), port.clone()] {
            ready(deadline)?;
            let Some(data) = resolve(&holder) else {
                continue;
            };
            ready(deadline)?;
            let (program, name) = name_port(&port, hint);
            let config = if hint.is_some() {
                config_of(configs, program).cloned().unwrap_or_default()
            } else {
                Config::default()
            };
            let Some((title_id, title)) = title_of(&data, known, config.saves.is_some(), deadline)
            else {
                continue;
            };
            let mut mods = vec![
                ModsFolder::plain(port.join("mods")),
                ModsFolder::plain(port.join("bin/mods")),
            ];
            if program == Program::Lmb {
                mods.push(ModsFolder::plain(port.join("bin/plugins")));
            }
            mods.extend(config.mods.iter().cloned().map(ModsFolder::plain));
            if program == Program::Larp {
                mods.retain(|folder| !machine_larp_mods(&folder.path, homes));
            }
            let main = saves_of(&title, &config, deadline)?;
            let place = Place {
                name,
                program,
                data,
                port: Some(port),
                title,
                title_id,
            };
            return Some(Found {
                saves: saves_of_place(program, &place.title, main, deadline),
                place,
                mods,
            });
        }
    }
    None
}

/// The places' saves: the title's own and, for Tequila and VIctory, each player's profile.
fn saves_of_place(
    program: Program,
    title: &Path,
    main: SavePlace,
    deadline: Instant,
) -> Vec<SavePlace> {
    let mut saves = vec![main];
    if !program.profiles() {
        return saves;
    }
    for folder in child_folders(&title.join("profiles")) {
        if late(deadline) {
            break;
        }
        let Some(player) = folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        let Some(saves_folder) = resolve(&folder.join("saves")) else {
            continue;
        };
        saves.push(SavePlace {
            saves: saves_folder,
            storage: resolve(&folder.join("storage")),
            player: Some(player),
        });
    }
    saves
}

/// The title's own saves and storage, with Gimzzy's configured folders where they are named.
fn saves_of(title: &Path, config: &Config, deadline: Instant) -> Option<SavePlace> {
    ready(deadline)?;
    let saves = match &config.saves {
        Some(path) => resolve(path)?,
        None => resolve(&title.join("saves"))?,
    };
    ready(deadline)?;
    let storage = match &config.storage {
        Some(path) => resolve(path),
        None => resolve(&title.join("storage")),
    };
    Some(SavePlace {
        saves,
        storage,
        player: None,
    })
}
