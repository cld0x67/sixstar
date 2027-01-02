//! Decides what larp is started with, and writes nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use super::graphics;
use super::saved::{self, LeftOut};
use crate::engine::builds;
use crate::engine::find::join::Joined;
use crate::engine::find::{self, Refused};
use crate::engine::hardware::{Card, Maker};
use crate::engine::list::{Engine, LetThrough, Overrides, Place, Rules, Setting};
use crate::engine::mods::Tools;
use crate::engine::sandbox::{Devices, ExtraFolder, RawNodes};
use crate::engine::setup::{self, Ready, SavedProton};
use crate::engine::state::Settings;
use crate::engine::victory::{self, Folders};

/// The batch file larp is started through, in the game's folder, where the start begins. Each
/// start writes it anew.
const BATCH: &str = "sixstar-start.cmd";
/// The variables the batch file takes its paths from. `cmd` reads the file in a code page of its
/// own, which garbles a path beyond ASCII (measured 2026-12-13, GE-Proton11-17); Wine hands it a
/// variable as the path itself.
const LARP_PATH: &str = "SIXSTAR_LARP";
const GAME_PATH: &str = "SIXSTAR_GAME";
const LOG_PATH: &str = "SIXSTAR_LOG";
/// The copy of a bench's route, beside the batch file: the game reads its own folder in the sandbox
/// and without it.
const ROUTE: &str = "sixstar-route.txt";
/// larp presses the gamepad's buttons as the file it names says. No setting of the table can name
/// it: only [`Start::follow`] sets it.
const INPUT_SCRIPT: &str = "LARP_INPUT_SCRIPT";
/// The builds that read a pad's own raw HID node, by their whole id in the signed list. larp's
/// official release does not beside `SDL3.dll`, which every install has. Neither it nor the larp
/// of a person's repository is a build of the list, so no id here can name one.
const READS_RAW_NODES: [&str; 3] = ["vodka", "vodka-rdna", "vodka-continued"];
/// What the release's `bin/` holds besides `larp.exe`.
const SHADER_REPLACE: &str = "shader-replace";
const FSR: &str = "fsr";
const FSR_LOADER: &str = "amd_fidelityfx_loader_dx12.dll";
const DLSS: &str = "dlss";
const DLSS_UPSCALER: &str = "nvngx_dlss.dll";
/// What larp's `run.sh` reads in a Proton to know that `PROTON_FSR4_UPGRADE` works there.
const FSR4_SWITCH: &[u8] = b"PROTON_FSR4_UPGRADE";
const FSR4_PROVIDER: &str = "files/lib/wine/x86_64-windows/amdxc64.dll";
const FSR4_PROVIDER_MARK: &[u8] = b"UpdateFfxApiProviderEx";
/// Far above both files of GE-Proton11-17 (the script 150 KB, the library 2 MB).
const READ_LIMIT: u64 = 64 << 20;
/// NVIDIA's driver stops indexing its shader cache at 4 GiB and stalls again past it
/// (`docs/research/launcher/nvidia-linux.md`, section 4, row 8).
const NVIDIA_CACHE_SIZE: &str = "4026531840";

/// What the start is made from.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    pub settings: &'a Settings,
    /// The card the game runs on, when one is known.
    pub card: Option<&'a Card>,
    /// The preset's settings and the person's single changes, as plain values: of two with one
    /// name, the later one counts. A name the Proton page's switches decide is ignored.
    pub preset: &'a [Setting],
    pub ready: &'a Ready,
    pub game: &'a Joined,
    /// The data folder, whose lock keeps a second game of it from starting.
    pub data_folder: &'a Path,
    /// The run log, which larp writes.
    pub log: &'a Path,
    /// The socket of the person's Wayland session, when there is one.
    pub wayland: Option<&'a Path>,
    /// The processors of the computer.
    pub processors: usize,
    /// The installed build that starts in larp's place, with the rows and swaps its list entry
    /// or record names.
    pub build: Option<&'a builds::Installed>,
}

/// Everything larp is started with: one value, built without starting anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// umu's `umu-run`.
    pub program: PathBuf,
    /// `cmd /c <batch file>`.
    pub arguments: Vec<OsString>,
    pub variables: BTreeMap<OsString, OsString>,
    /// Where the batch file goes, and what it says.
    pub batch: PathBuf,
    pub batch_text: String,
    /// The route larp follows in place of a person's hands, set by [`Start::follow`] alone.
    pub route: Option<Route>,
    /// larp's arguments after `--execute`, from the preset.
    pub larp_arguments: Vec<String>,
    pub log: PathBuf,
    /// The line the run log starts with when the start runs a larp from the person's repository:
    /// its link and version. `None` for the official larp, and never printed by [`Self`]'s
    /// `Display`.
    pub larp_log: Option<String>,
    pub data_folder: PathBuf,
    /// The folder everything above was checked in, which the start asks for once more.
    pub tools: Tools,
    pub isolation: Isolation,
    /// Switches that are on and that this launcher cannot give the game yet. The game starts
    /// without what they would allow, never with less protection.
    pub withheld: Vec<Switch>,
    /// What the start writes into larp's own files before larp runs, and what it refuses.
    pub graphics: graphics::Planned,
    /// Whether the lists are off for this start.
    pub overrides: Overrides,
    /// What the lists let through, for the run log and the report.
    pub let_through: LetThrough,
    /// Saved entries the lists refuse: left out of the start and named.
    pub left_out: Vec<LeftOut>,
    /// The installed build this start runs, whose record takes the list's rules at the start.
    pub build: Option<builds::Installed>,
}

/// larp's input script: timed presses of the gamepad's buttons, one step a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// Where the start writes it, in the game's folder.
    pub path: PathBuf,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Isolation {
    Sandbox(Fence),
    /// The person turned the sandbox off.
    None,
}

/// What the sandbox shows the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fence {
    /// Whether the game is heard. It has a sound output either way.
    pub sound: bool,
    /// Whether the game hears the desktop's default input. It has a sound input either way.
    pub microphone: bool,
    /// The computer whose gamepads the game sees, or `None` when it sees none.
    pub controllers: Option<Devices>,
    /// Whether it also sees the raw HID nodes of those gamepads.
    pub raw_nodes: RawNodes,
    pub wayland: PathBuf,
    /// The shared data inside is hidden when a private set is mounted.
    pub game: PathBuf,
    pub saves: Box<crate::engine::sandbox::SaveMounts>,
    pub read_only: Vec<PathBuf>,
    /// The person's extra folders, and the run log, which larp writes.
    pub extra: Vec<ExtraFolder>,
}

/// A switch of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Network,
}

impl fmt::Display for Switch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Network => "network",
        })
    }
}

/// Why the start cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("{} is not Unicode, so larp cannot be given it", path.display())]
    NotUnicode { path: PathBuf },
    #[error("larp cannot be started with the path {}: it holds {}", .0.path.display(), .0.character)]
    Refused(Refused),
    /// Proton's container takes its folders as one list split at `:`.
    #[error("{} holds a colon, which Proton's container cannot be given", path.display())]
    Colon { path: PathBuf },
    #[error("the sandbox needs a Wayland session, and there is none")]
    NoWaylandSession,
}

impl Settings {
    pub(crate) fn launch_overrides(&self) -> impl Iterator<Item = (&String, &String)> {
        self.wayland_driver_options
            .iter()
            .chain(&self.extra_variables)
    }
}

/// Builds what larp is started with. Reads a few of larp's and Proton's files, and writes nothing.
///
/// # Errors
///
/// A [`PlanError`] when a path cannot reach larp, or the sandbox has no session to show the game on.
pub fn plan(inputs: &Inputs<'_>) -> Result<Start, PlanError> {
    let Inputs {
        settings,
        ready,
        game,
        ..
    } = *inputs;
    let victorys = inputs
        .build
        .filter(|build| build.is_victorys())
        .map(|build| (build, Folders::of(inputs.data_folder, &build.id)));
    let engine = inputs.build.map_or(Engine::Larp, |build| build.engine);
    let overrides = Overrides::of(settings).with_engine(engine);
    let mut variables = Variables::default();
    for (name, value) in ready.environment() {
        variables.set(name, value);
    }
    let private_saves = (ready.saves != ready.game.join("data")).then(|| ready.saves.clone());
    let title_id = settings
        .game_folder
        .as_deref()
        .and_then(|folder| find::title_id(folder).ok())
        .unwrap_or(0);
    if let Some((build, folders)) = &victorys {
        for (name, path) in victory::paths(folders, build, &game.exe) {
            variables.set(name, windows(&path)?);
        }
        for (name, value) in victory::switches(settings.hdr) {
            variables.set(name, value);
        }
    } else {
        larps_variables(inputs, title_id, &mut variables)?;
    }
    if let Some(card) = inputs.card {
        let shader_cache = if let Some((_, folders)) = &victorys {
            folders.cache.join(setup::NVIDIA_SHADER_CACHE)
        } else {
            let build = builds::saves_build_id(settings, inputs.data_folder);
            setup::nvidia_shader_cache(inputs.data_folder, build.as_deref())
        };
        about_card(card, shader_cache, &mut variables);
    }
    let own_names: BTreeSet<OsString> = variables.0.keys().cloned().collect();
    let (accepted, prepared) = if victorys.is_some() {
        (Vec::new(), graphics::Prepared::default())
    } else {
        let accepted = saved::given(settings, inputs.preset);
        let own = graphics::own_defaults(inputs.card, &ready.larp_exe);
        let empty = Rules::default();
        let prepared = graphics::prepare(
            inputs.data_folder,
            &ready.saves,
            title_id,
            settings,
            &accepted,
            &own,
            inputs.build.map_or(&empty, |build| &build.rules),
        );
        (accepted, prepared)
    };
    let mut larp_arguments = Arguments::default();
    for setting in &accepted {
        // A key the table lacks goes to larp's files alone.
        let Some(allowed) = setting.allowed() else {
            continue;
        };
        // The Proton page's switches alone decide their names over a preset, a fix or a single
        // change: the page shows what runs.
        if setting.switch_decided() {
            continue;
        }
        if allowed.f10.is_some() {
            if let Some((place, value)) = prepared.routes.get(allowed.name) {
                match place {
                    Place::Variable => variables.set(setting.name(), value.as_str()),
                    Place::Argument => larp_arguments.set(setting.name(), value.as_str()),
                    Place::File => {}
                }
            }
            continue;
        }
        if setting.is_default() {
            continue;
        }
        match allowed.place {
            Place::Variable => variables.set(setting.name(), setting.value()),
            Place::Argument => larp_arguments.set(setting.name(), setting.value()),
            Place::File => {}
        }
    }
    let hdr_names: &[&str] = match engine {
        Engine::Larp => &["PROTON_ENABLE_HDR", "DXVK_HDR", "LARP_HDR"],
        Engine::Victory => &["PROTON_ENABLE_HDR", "DXVK_HDR"],
    };
    for &name in hdr_names {
        if settings.hdr {
            variables.set(name, "1");
        } else {
            variables.remove(name);
        }
    }
    if settings.ntsync {
        variables.remove("PROTON_NO_NTSYNC");
    } else {
        variables.set("PROTON_NO_NTSYNC", "1");
    }
    let typed = saved::typed(settings, &own_names);
    let saved::Typed {
        rows,
        variables: typed_variables,
        mut let_through,
        left_out: typed_left_out,
    } = match engine {
        Engine::Larp => typed,
        Engine::Victory => typed.without_larps(),
    };
    for setting in &rows {
        match setting.place() {
            Place::Variable => variables.set(setting.name(), setting.value()),
            Place::Argument => larp_arguments.set(setting.name(), setting.value()),
            Place::File => {}
        }
    }
    for (name, value) in typed_variables {
        variables.set(name, value);
    }
    let_through.settings = saved::beyond_the_table(&accepted);
    let mut left_out = match engine {
        Engine::Larp => saved::left_out_changes(settings),
        Engine::Victory => Vec::new(),
    };
    left_out.extend(typed_left_out);
    match SavedProton::of(settings) {
        SavedProton::Kept => {}
        SavedProton::LetThrough(path) => let_through.proton = Some(path),
        SavedProton::LeftOut { path, why } => left_out.push(LeftOut {
            name: path.display().to_string(),
            why: why.to_string(),
        }),
    }
    // larp's `run.sh` leaves vkd3d-proton's own cache alone where larp's is off.
    if engine == Engine::Larp && variables.get("LARP_PIPELINE_BLOBS") != Some(OsStr::new("0")) {
        variables.set("VKD3D_CONFIG", "pipeline_library_app_cache");
    }

    let batch = ready.game.join(BATCH);
    let mut read_only = ready.read_only.clone();
    read_only.extend(game.read_only.iter().cloned());
    let mut extra: Vec<ExtraFolder> = settings
        .extra_folders
        .iter()
        .map(|folder| ExtraFolder {
            path: folder.path.clone(),
            writable: folder.writable,
        })
        .collect();
    extra.push(ExtraFolder {
        path: inputs.log.to_owned(),
        writable: true,
    });
    // Proton's own container shows what is listed here, and the game's files lie outside the home.
    let (writable, unwritable): (Vec<_>, Vec<_>) = extra.iter().partition(|folder| folder.writable);
    let writable: Vec<&Path> = [ready.game.as_path()]
        .into_iter()
        .chain(private_saves.as_deref())
        .chain(writable.iter().map(|folder| folder.path.as_path()))
        .collect();
    let unwritable: Vec<&Path> = read_only
        .iter()
        .map(PathBuf::as_path)
        .chain(unwritable.iter().map(|folder| folder.path.as_path()))
        .collect();
    variables.set("PRESSURE_VESSEL_FILESYSTEMS_RW", folder_list(&writable)?);
    variables.set("PRESSURE_VESSEL_FILESYSTEMS_RO", folder_list(&unwritable)?);

    let isolation = if settings.sandbox_off {
        if inputs.wayland.is_some() {
            variables.set("PROTON_ENABLE_WAYLAND", "1");
        }
        Isolation::None
    } else {
        variables.set("PROTON_ENABLE_WAYLAND", "1");
        Isolation::Sandbox(Fence {
            sound: settings.sound,
            microphone: settings.microphone,
            controllers: settings.controllers.then(Devices::host),
            raw_nodes: raw_nodes(settings),
            wayland: inputs
                .wayland
                .ok_or(PlanError::NoWaylandSession)?
                .to_owned(),
            game: ready.game.clone(),
            saves: Box::new(crate::engine::sandbox::SaveMounts {
                private: private_saves,
                other_data_folders: settings.other_data_folders(inputs.data_folder),
            }),
            read_only,
            extra,
        })
    };
    let withheld = if settings.sandbox_off {
        Vec::new()
    } else {
        [(settings.network, Switch::Network)]
            .into_iter()
            .filter_map(|(on, switch)| on.then_some(switch))
            .collect()
    };

    let larp_arguments: Vec<String> = larp_arguments
        .0
        .into_iter()
        .flat_map(<[String; 2]>::from)
        .collect();
    variables.set(LARP_PATH, windows(&ready.larp_exe)?);
    variables.set(GAME_PATH, windows(&game.exe)?);
    variables.set(LOG_PATH, windows(inputs.log)?);
    let batch_text = batch_text(engine, &larp_arguments);
    // By its name alone, in the folder Proton starts in: `cmd /c` drops the quotes around a path
    // that holds `&`, `^` or `(` and then reads those as its own (measured 2026-12-13, GE-Proton11-17).
    let arguments = vec!["cmd".into(), "/c".into(), BATCH.into()];
    // The line names the repository larp only when the program this start prepared is that
    // larp's: a start that runs another program never claims it.
    let larp_log = builds::larp_in_use(settings, inputs.data_folder)
        .filter(|(_, installed)| {
            builds::prepared_program(ready.tools.path(), installed) == ready.larp_exe
        })
        .map(|(build, installed)| {
            format!(
                "sixstar: larp from {}, version {}",
                build.repository, installed.version
            )
        });
    Ok(Start {
        program: ready.umu_run.clone(),
        arguments,
        variables: variables.0,
        batch,
        batch_text,
        route: None,
        larp_arguments,
        log: inputs.log.to_owned(),
        larp_log,
        data_folder: inputs.data_folder.to_owned(),
        tools: ready.tools.clone(),
        isolation,
        withheld,
        graphics: prepared.planned,
        overrides,
        let_through,
        left_out,
        build: inputs.build.cloned(),
    })
}

impl Start {
    /// Has larp press the gamepad's buttons as `script` says, for a run nobody plays. The start
    /// writes the script into the game's folder and names it in `LARP_INPUT_SCRIPT`, which no
    /// setting can name.
    ///
    /// # Errors
    ///
    /// A [`PlanError`] when the game's folder has a path larp cannot be given.
    pub fn follow(&mut self, script: String) -> Result<(), PlanError> {
        let path = self.batch.with_file_name(ROUTE);
        self.variables
            .insert(INPUT_SCRIPT.into(), windows(&path)?.into());
        self.route = Some(Route { path, text: script });
        Ok(())
    }
}

/// Whether the build these settings choose from the signed list reads a pad's raw node. A start
/// never runs another program than the chosen build's: one that is not there is refused.
fn raw_nodes(settings: &Settings) -> RawNodes {
    match settings.build.as_deref() {
        Some(id) if READS_RAW_NODES.contains(&id) => RawNodes::Passed,
        _ => RawNodes::Withheld,
    }
}

/// What larp alone reads, and what its release does for each card's maker.
fn larps_variables(
    inputs: &Inputs<'_>,
    title_id: u32,
    variables: &mut Variables,
) -> Result<(), PlanError> {
    let ready = inputs.ready;
    let larp_bin = ready.larp_exe.parent().unwrap_or(&ready.larp_exe);
    variables.set("LARP_CACHE_DIR", windows(&ready.caches)?);
    variables.set("LARP_DATA_DIR", windows(&ready.saves)?);
    let title_folder = ready.saves.join(format!("{title_id:08X}"));
    variables.set(
        "LARP_CONTROLS_INI",
        windows(&title_folder.join("controls.ini"))?,
    );
    // A previous run ended by Stop leaves larp's safe-mode marker; an explicit off skips its
    // recovery prompt.
    variables.set("LARP_SAFE_MODE", "0");
    let shader_replace = larp_bin.join(SHADER_REPLACE);
    if shader_replace.is_dir() {
        variables.set("LARP_SHADER_REPLACE", windows(&shader_replace)?);
    }
    variables.set("LARP_DSTORAGE_WORKERS", storage_workers(inputs.processors));
    variables.set("LARP_DSTORAGE_STAGING_MB", "128");
    variables.set("LARP_DSTORAGE_CACHE_GB", "64");
    match inputs.card.map(|card| card.maker) {
        Some(Maker::Amd) => {
            variables.set("LARP_AMD_GLASS_PREPASS", "1");
            if knows_fsr4(&ready.proton) {
                variables.set("PROTON_FSR4_UPGRADE", "1");
            }
            let fsr = larp_bin.join(FSR);
            if fsr.join(FSR_LOADER).is_file() {
                variables.set("LARP_FSR_PATH", windows(&fsr)?);
            }
        }
        Some(Maker::Nvidia) => {
            // The release's own DLSS, never the driver's files: with the driver's older
            // `nvngx_dlssg.dll` beside the release's DLSS, frame generation went off (larp commit
            // `151f886c`). A link, which can lead out of what the sandbox shows, or a file that
            // does not open names no folder.
            let dlss = larp_bin.join(DLSS);
            if readable_file(&dlss.join(DLSS_UPSCALER)) {
                variables.set("LARP_DLSS_PATH", windows(&dlss)?);
            }
        }
        Some(Maker::Intel | Maker::Other) | None => {}
    }
    Ok(())
}

/// What the card's driver gets whatever program runs on it, and the pin of [`Card::pin`].
fn about_card(card: &Card, shader_cache: PathBuf, variables: &mut Variables) {
    match card.maker {
        Maker::Amd => variables.set("AMD_VULKAN_ICD", "RADV"),
        Maker::Nvidia => {
            variables.set("PROTON_FORCE_NVAPI", "1");
            variables.set("__GL_SHADER_DISK_CACHE", "1");
            variables.set("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP", "0");
            variables.set("__GL_SHADER_DISK_CACHE_SIZE", NVIDIA_CACHE_SIZE);
            variables.set("__GL_SHADER_DISK_CACHE_PATH", shader_cache);
        }
        Maker::Intel | Maker::Other => {}
    }
    for (name, value) in card.pin() {
        variables.set(name, value);
    }
}

/// Two thirds of the processors, from 4 to 16, as larp's `run.sh` counts them.
fn storage_workers(processors: usize) -> String {
    (processors.saturating_mul(2) / 3).clamp(4, 16).to_string()
}

/// Whether this Proton replaces FSR 3.1 by FSR 4, as larp's `run.sh` finds out.
fn knows_fsr4(proton: &Path) -> bool {
    holds(&proton.join("proton"), FSR4_SWITCH)
        && holds(&proton.join(FSR4_PROVIDER), FSR4_PROVIDER_MARK)
}

/// A file of its own, no link, that opens.
fn readable_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| found.is_file()) && fs::File::open(path).is_ok()
}

fn holds(file: &Path, piece: &[u8]) -> bool {
    let small = fs::metadata(file).is_ok_and(|found| found.is_file() && found.len() <= READ_LIMIT);
    small
        && fs::read(file)
            .is_ok_and(|bytes| bytes.windows(piece.len()).any(|window| window == piece))
}

/// The path as larp gets it, on Wine's drive `Z:`.
fn windows(path: &Path) -> Result<String, PlanError> {
    find::characters(path).map_err(PlanError::Refused)?;
    setup::windows_path(path)
        .and_then(|path| path.into_string().ok())
        .ok_or_else(|| PlanError::NotUnicode {
            path: path.to_owned(),
        })
}

/// Paths as pressure-vessel takes them in one variable.
fn folder_list<P: AsRef<Path>>(paths: &[P]) -> Result<OsString, PlanError> {
    let mut list = OsString::new();
    for path in paths {
        let path = path.as_ref();
        find::colon(path).map_err(|refused| PlanError::Colon { path: refused.path })?;
        if !list.is_empty() {
            list.push(":");
        }
        list.push(path);
    }
    Ok(list)
}

/// What the batch file says: the start as in larp's release, its output into the run log, then the
/// program's exit code, which umu does not pass on. The paths come from the variables, so the file
/// holds ASCII alone.
fn batch_text(engine: Engine, arguments: &[String]) -> String {
    let (name, code) = match engine {
        Engine::Larp => ("larp", "LARP_RC"),
        Engine::Victory => ("VIctory", "VICTORY_RC"),
    };
    let mut command = format!("\"%{LARP_PATH}%\" run \"%{GAME_PATH}%\" --execute");
    for argument in arguments {
        command.push_str(" \"");
        command.push_str(argument);
        command.push('"');
    }
    format!(
        "@echo off\r\n\
         {command} >> \"%{LOG_PATH}%\" 2>&1\r\n\
         set {code}=%ERRORLEVEL%\r\n\
         echo [{name} exited with code %{code}%] >> \"%{LOG_PATH}%\"\r\n\
         exit /b %{code}%\r\n"
    )
}

#[derive(Debug, Default)]
struct Variables(BTreeMap<OsString, OsString>);

impl Variables {
    fn set(&mut self, name: impl Into<OsString>, value: impl Into<OsString>) {
        self.0.insert(name.into(), value.into());
    }

    fn remove(&mut self, name: &str) {
        self.0.remove(OsStr::new(name));
    }

    fn get(&self, name: &str) -> Option<&OsStr> {
        self.0.get(OsStr::new(name)).map(OsString::as_os_str)
    }
}

/// larp's options in the order they first came, each with its last value.
#[derive(Debug, Default)]
struct Arguments(Vec<(String, String)>);

impl Arguments {
    fn set(&mut self, name: &str, value: &str) {
        match self.0.iter_mut().find(|(known, _)| known == name) {
            Some((_, old)) => value.clone_into(old),
            None => self.0.push((name.to_owned(), value.to_owned())),
        }
    }
}

impl fmt::Display for Start {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "program: {}", self.program.display())?;
        let arguments: Vec<_> = self.arguments.iter().map(|a| a.to_string_lossy()).collect();
        writeln!(f, "arguments: {}", arguments.join(" "))?;
        writeln!(f, "variables:")?;
        for (name, value) in &self.variables {
            writeln!(
                f,
                "  {}={}",
                name.to_string_lossy(),
                value.to_string_lossy()
            )?;
        }
        writeln!(f, "batch file {}:", self.batch.display())?;
        for line in self.batch_text.lines() {
            writeln!(f, "  {line}")?;
        }
        writeln!(f, "log: {}", self.log.display())?;
        match &self.isolation {
            Isolation::Sandbox(fence) => {
                let switch = |on| if on { "on" } else { "off" };
                writeln!(
                    f,
                    "sandbox: on, sound {}, microphone {}",
                    switch(fence.sound),
                    switch(fence.microphone)
                )?;
                writeln!(f, "  writable: {}", fence.game.display())?;
                if let Some(private) = &fence.saves.private {
                    writeln!(
                        f,
                        "  empty, read-only: {}",
                        fence.game.join("data").display()
                    )?;
                    writeln!(f, "  writable: {}", private.display())?;
                }
                for folder in &fence.read_only {
                    writeln!(f, "  read-only: {}", folder.display())?;
                }
                for folder in &fence.extra {
                    let how = if folder.writable {
                        "writable"
                    } else {
                        "read-only"
                    };
                    writeln!(f, "  extra, {how}: {}", folder.path.display())?;
                }
            }
            Isolation::None => writeln!(f, "sandbox: off")?,
        }
        for switch in &self.withheld {
            writeln!(f, "not given yet: {switch}")?;
        }
        if self.overrides.lists_off() {
            writeln!(f, "lists: off, let through: {}", self.let_through)?;
        }
        for left_out in &self.left_out {
            writeln!(f, "left out: {left_out}")?;
        }
        if self.build.iter().any(builds::Installed::is_victorys) {
            return Ok(());
        }
        write_graphics(f, &self.graphics)
    }
}

/// `print-start` lists the values that go by file, one line per file.
fn write_graphics(f: &mut fmt::Formatter<'_>, graphics: &graphics::Planned) -> fmt::Result {
    writeln!(f, "graphics files:")?;
    if let Some(refusal) = &graphics.refuse {
        writeln!(
            f,
            "  refused: cannot use {}: {}",
            refusal.path.display(),
            refusal.reason
        )?;
        return Ok(());
    }
    for file in &graphics.files {
        if file.values.is_empty() {
            writeln!(f, "  {}: (none)", file.name)?;
            continue;
        }
        let listed: Vec<String> = file
            .values
            .iter()
            .map(|(key, value)| format!("{key} = {value}"))
            .collect();
        writeln!(f, "  {}: {}", file.name, listed.join(", "))?;
    }
    Ok(())
}
