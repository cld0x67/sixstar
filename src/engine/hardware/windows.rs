//! Everything the check reads from Windows, and the Windows check itself. `linux.rs` beside this
//! file holds the same names for Linux.
//!
//! The cards are asked in a process of their own, this program started a second time with
//! [`ASK`], inside a job that ends with the launcher: a driver that crashes or hangs takes only that
//! process with it. That process sends what DXGI and Direct3D 12 answered as it is, and this one
//! judges it. Untested on Windows: it asks what larp itself asks before it starts.

use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::io::AsHandle;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::ASK;
use super::cards::{
    Card, CardsError, Driver, DriverId, Feature, Kind, LONGEST_ANSWER, Maker, PATIENCE, REST, pick,
};
use super::check::{self, CpuFeature, Needs, Problem, Report, Space, SystemFacts, TOOLS};
use crate::engine::list::{CardMaker, Date};
use crate::engine::preset;
use crate::windows::{self as system, Command, Hive, Job};

/// Starts the line with the answer.
const MARK: &str = "sixstar-cards ";

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// The first build of Windows whose own Direct3D 12 knows shader model 6.6. Windows 10's stops at
/// 6.5, and larp brings a newer one of its own, which no other program can ask.
const FIRST_FULL_RUNTIME: u32 = 22_000;
/// `D3D_SHADER_MODEL_6_6`.
const SHADER_MODEL_6_6: i32 = 0x66;
/// `D3D12_MESH_SHADER_TIER_1`.
const MESH_SHADERS: i32 = 10;
/// `D3D12_RAYTRACING_TIER_1_0`, without which larp stops, and `_1_1`, without which places with
/// indirect light stay dark.
const RAY_TRACING: i32 = 10;
const FULL_RAY_TRACING: i32 = 11;
/// A card that Direct3D does not say shares the processor's memory counts as one of its own from
/// this much memory on.
const OWN_CARD_MEMORY: u64 = GIB;

/// The files of Microsoft's Visual C++ 2015-2022 runtime that `larp.exe` loads.
const VISUAL_CPP: [&str; 3] = ["MSVCP140.dll", "VCRUNTIME140.dll", "VCRUNTIME140_1.dll"];
const BIN: &str = "bin";
const LARP_EXE: &str = "bin\\larp.exe";
/// What Play needs of larp's package besides the runtime, with whether each is a folder.
const PACKAGE: [(&str, bool); 5] = [
    (LARP_EXE, false),
    ("bin\\shader-replace", true),
    ("bin\\D3D12\\D3D12Core.dll", false),
    ("bin\\dlss", true),
    ("bin\\fsr", true),
];

/// The driver's own shader heap, below which larp warns on every card.
const HEAP_FLOOR: u32 = 1024;
/// larp's heap for cards of 12 GB and more.
const LARGE_HEAP: u32 = 2048;
/// The least a card sold with 12 GB reports; one of 11 GB reports 11 GiB.
const LARGE_HEAP_FROM: u64 = 11 * GIB + GIB / 2;
/// How `larp.exe nv-profile` says that no profile sets the heap.
const DRIVER_HEAP: &str = "not set (the driver's 512 MiB)";
const DRIVER_HEAP_MIB: u32 = 512;
const NV_PROFILE_PATIENCE: Duration = Duration::from_secs(5);
/// How long a person has for Windows' prompt and larp for its change.
const ELEVATED_PATIENCE: Duration = Duration::from_mins(2);

/// The first NVIDIA driver with DLSS 4 frame generation, and fewer driver resets.
const DLSS_DRIVER: ([u32; 3], &str) = ([572, 16, 0], "572.16");

const GPU_PREFERENCES: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const HIGH_PERFORMANCE: &str = "GpuPreference=2";
const MEMORY_MANAGEMENT: &str =
    r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
const GRAPHICS_DRIVERS: &str = r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
/// `HwSchMode` with hardware-accelerated GPU scheduling off, and on.
const SCHEDULING_OFF: u32 = 1;
const SCHEDULING_ON: u32 = 2;
/// larp's commit is the computer's memory and the card's; the page file holds what the memory
/// does not, and never less than the second size.
const COMMIT: u64 = 36 * GIB;
const LEAST_PAGE_FILE: u64 = 16 * GIB;
/// What a page file that Windows sizes needs free on its drive.
const PAGE_FILE_ROOM: u64 = 20 * GIB;
/// The least memory a program can still commit and play: the game commits about 9 to 12 GB
/// (victory-bogdy's pre-play check warns below 8 GiB).
const LEAST_COMMIT: u64 = 8 * GIB;

/// The computer to look at.
#[derive(Debug, Clone)]
pub struct Computer {
    /// This program, which is started a second time to ask the graphics drivers.
    pub launcher: PathBuf,
    /// What the check reads of Windows itself; `None` reads this computer's at each check.
    pub facts: Option<Facts>,
}

impl Computer {
    /// The one this program runs on.
    #[must_use]
    pub fn this() -> Self {
        Self {
            // A program that cannot name its own file starts nothing, and the check says so.
            launcher: env::current_exe().unwrap_or_default(),
            facts: None,
        }
    }
}

/// What the check reads of Windows itself. `None` is a value nobody could read, which sends
/// nobody away.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// The computer's memory (RAM) in bytes.
    pub memory: Option<u64>,
    /// The threads this process may run on at once.
    pub threads: Option<u32>,
    /// The processor's name, as Windows names it.
    pub processor: Option<String>,
    /// The processor's physical cores.
    pub cores: Option<u32>,
    /// The processor features it has; `None` where they could not be asked.
    pub features: Option<Vec<CpuFeature>>,
    /// Bytes the person can still write where the data folder's `tools` lies, which takes the
    /// downloads.
    pub space: Option<u64>,
    /// Those on the drive of the data folder itself, where `tools` leads to another one.
    pub shader_space: Option<u64>,
    /// Those on the drive the data folder lies on, or would lie on.
    pub disk_free: Option<u64>,
    /// Windows' `System32`, where an installed Visual C++ runtime lies.
    pub system_folder: Option<PathBuf>,
    /// The values of Windows' Graphics settings (`UserGpuPreferences`), under the exact path of the
    /// program each is for.
    pub gpu_preferences: BTreeMap<PathBuf, String>,
    pub page_file: Option<PageFile>,
    /// `HwSchMode`: 2 with hardware-accelerated GPU scheduling on, 1 off.
    pub gpu_scheduling: Option<u32>,
    /// `AutoGameModeEnabled`: `Some(false)` when Windows holds 0, `Some(true)` for another value,
    /// `None` where the value is absent.
    pub game_mode: Option<bool>,
    /// Windows' build number.
    pub windows_build: Option<u32>,
    /// The most this process can still commit, in bytes: memory and page file together.
    pub commit_free: Option<u64>,
}

/// How Windows keeps its page file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageFile {
    Off,
    /// Sizes the person set: the most the page files may grow to together, in bytes.
    Fixed {
        maximum: u64,
    },
    /// Windows sizes it; `free` is the bytes free on its drive.
    SystemManaged {
        free: Option<u64>,
    },
}

/// How a program started with administrator rights ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevated {
    /// It ran, and ended with this exit code.
    Ended(u32),
    /// The person said no to Windows' prompt.
    Declined,
}

/// The shader heap after [`raise_shader_heap`], as larp reads it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raised {
    /// At least 1024 MiB: the advice is gone.
    Cleared {
        found: u32,
    },
    StillSmall {
        found: u32,
    },
}

/// Why the shader heap was not raised. `command` is what a person runs in a terminal opened as
/// administrator to raise it by hand.
#[derive(Debug, thiserror::Error)]
pub enum HeapError {
    #[error("larp sets the shader heap to 1024 or 2048 MiB, not {mebibytes}")]
    Size { mebibytes: u32 },
    #[error("the administrator prompt was declined; as administrator run {command}")]
    Declined { command: String },
    #[error("cannot run {command} as administrator: {source}")]
    Elevation { command: String, source: io::Error },
    #[error("larp's nv-profile named no shader heap after {command}")]
    Unread { command: String },
}

/// What came back for one card, judged.
#[derive(Debug, Clone)]
struct Asked {
    card: Card,
    /// Windows could not answer one of the questions larp asks.
    unknown: bool,
    /// DirectX ray tracing tier 1.0 for sure.
    partial: bool,
    /// Resizable BAR / Smart Access Memory, as Direct3D 12 answered.
    rebar: Option<bool>,
    /// The driver's release day, from Windows' device records.
    driver_date: Option<Date>,
    /// The user-mode driver's version as DXGI gave it, before NVIDIA's marketing number.
    raw_driver: Option<[u16; 4]>,
}

/// What the asking process sends.
#[derive(Debug, Serialize, Deserialize)]
enum Answer {
    Adapters(Seen),
    Refused(String),
}

#[derive(Debug, Serialize, Deserialize)]
struct Seen {
    /// Windows' build number.
    build: Option<u32>,
    adapters: Vec<SeenAdapter>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SeenAdapter {
    name: String,
    vendor: u32,
    video_memory: u64,
    software: bool,
    remote: bool,
    driver: Option<[u16; 4]>,
    unified_memory: Option<bool>,
    barycentrics: Option<bool>,
    mesh_shader_tier: Option<i32>,
    shader_model: Option<i32>,
    ray_tracing_tier: Option<i32>,
    #[serde(default)]
    rebar: Option<bool>,
    #[serde(default)]
    driver_date: Option<u64>,
}

impl From<system::Adapter> for SeenAdapter {
    fn from(adapter: system::Adapter) -> Self {
        let system::Adapter {
            name,
            vendor,
            video_memory,
            software,
            remote,
            driver,
            unified_memory,
            barycentrics,
            mesh_shader_tier,
            shader_model,
            ray_tracing_tier,
            rebar,
            driver_date,
        } = adapter;
        Self {
            name,
            vendor,
            video_memory,
            software,
            remote,
            driver,
            unified_memory,
            barycentrics,
            mesh_shader_tier,
            shader_model,
            ray_tracing_tier,
            rebar,
            driver_date,
        }
    }
}

/// Asks DXGI and Direct3D 12 in this process and returns what the check reads. A broken driver
/// can end the process or never return, so only the program started for it calls this; the job it
/// runs in ends it with the launcher.
#[must_use]
pub fn answer() -> String {
    let answer = match system::adapters() {
        Ok(adapters) => Answer::Adapters(Seen {
            build: build(),
            adapters: adapters.into_iter().map(SeenAdapter::from).collect(),
        }),
        Err(error) => Answer::Refused(error.to_string()),
    };
    let json = serde_json::to_string(&answer).expect("plain data always has a JSON form");
    format!("\n{MARK}{json}\n")
}

/// Asks the graphics drivers for every card larp could run on. `launcher` is this program,
/// started a second time with [`ASK`].
///
/// Blocks, for 9 s at the most.
///
/// # Errors
///
/// [`CardsError`] says whether a driver is to blame.
pub fn cards(launcher: &Path) -> Result<Vec<Card>, CardsError> {
    Ok(ask(launcher)?.into_iter().map(|asked| asked.card).collect())
}

/// Asks the graphics drivers and looks at Windows. Blocks for as long as [`cards`] does and for
/// larp's `nv-profile` after it, so it belongs on a thread other than the window's.
#[must_use]
pub fn check(computer: &Computer, needs: &Needs) -> Report {
    let facts = computer.facts.clone().unwrap_or_else(|| Facts::read(needs));
    let (asked, mut problems) = match ask(&computer.launcher) {
        Ok(asked) => (asked, Vec::new()),
        Err(error) => (Vec::new(), vec![asking_failed(error)]),
    };
    let cards: Vec<Card> = asked.iter().map(|asked| asked.card.clone()).collect();
    let card = pick(&cards).cloned();
    let picked = card
        .as_ref()
        .and_then(|card| asked.iter().find(|asked| asked.card == *card));
    let no_card = problems.is_empty() && picked.is_none();
    match picked {
        Some(picked) => problems.extend(judge(picked)),
        None if no_card => problems.push(Problem::NoGraphicsCard),
        None => {}
    }
    problems.extend(processor_lacks(needs, &facts));
    problems.extend(check::about_memory(facts.memory));
    let tools = needs.data_folder.join(TOOLS);
    let space = Space {
        folder: if facts.shader_space.is_some() {
            fs::read_link(&tools).unwrap_or(tools)
        } else {
            needs.data_folder.clone()
        },
        downloads: facts.space,
        shaders: facts.shader_space,
    };
    problems.extend(check::about_space(&space, needs));
    problems.extend(about_larp(needs, &facts, card.as_ref(), cards.len()));
    problems.extend(about_windows(&facts, card.as_ref()));
    if no_card {
        problems.retain(|problem| !problem.blocks() || *problem == Problem::NoGraphicsCard);
    }
    // Stable: what blocks stays in its order, and so does the advice.
    problems.sort_by_key(|problem| !problem.blocks());
    let system = SystemFacts {
        processor: facts.processor.clone(),
        cores: facts.cores,
        card_family: family(card.as_ref()),
        driver_date: picked.and_then(|asked| asked.driver_date),
        disk_free: facts.disk_free,
        windows_build: facts.windows_build,
        rebar: picked.and_then(|asked| asked.rebar),
        hags: match facts.gpu_scheduling {
            Some(SCHEDULING_ON) => Some(true),
            Some(SCHEDULING_OFF) => Some(false),
            _ => None,
        },
        game_mode: facts.game_mode,
    };
    Report {
        cards,
        card,
        wayland: None,
        memory: facts.memory,
        threads: facts.threads,
        // The window knows its display; a start without one plans for none.
        display: None,
        system,
        problems,
    }
}

/// Raises NVIDIA's shader heap for `larp` to `mebibytes` with larp's own `nv-profile --mb`, which
/// needs administrator rights: `elevate` runs it so, as [`elevate`] does through Windows' prompt.
/// Then larp's `nv-profile` reads the heap again.
///
/// # Errors
///
/// [`HeapError`], with the command that raises it by hand where one would.
pub fn raise_shader_heap(
    larp: &Path,
    mebibytes: u32,
    elevate: impl FnOnce(&Path, &[&str]) -> io::Result<Elevated>,
) -> Result<Raised, HeapError> {
    if ![HEAP_FLOOR, LARGE_HEAP].contains(&mebibytes) {
        return Err(HeapError::Size { mebibytes });
    }
    let size = mebibytes.to_string();
    let arguments = ["nv-profile", "--mb", size.as_str()];
    let command = format!("\"{}\" {}", larp.display(), arguments.join(" "));
    match elevate(larp, &arguments) {
        Ok(Elevated::Ended(_)) => {}
        Ok(Elevated::Declined) => return Err(HeapError::Declined { command }),
        Err(source) => return Err(HeapError::Elevation { command, source }),
    }
    let Some(Heap { found, .. }) = shader_heap(larp) else {
        return Err(HeapError::Unread { command });
    };
    Ok(if found >= HEAP_FLOOR {
        Raised::Cleared { found }
    } else {
        Raised::StillSmall { found }
    })
}

/// Runs `program` with `arguments` after Windows' prompt for administrator rights, and waits two
/// minutes at most for it to end. Each argument is one word without quotes.
///
/// # Errors
///
/// When an argument is not one word, Windows cannot run the program, or it still runs after two
/// minutes.
pub fn elevate(program: &Path, arguments: &[&str]) -> io::Result<Elevated> {
    let one_word =
        |argument: &&str| !argument.is_empty() && !argument.contains(char::is_whitespace);
    if !arguments.iter().all(one_word) || arguments.iter().any(|argument| argument.contains('"')) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not one word each: {arguments:?}"),
        ));
    }
    let parameters = arguments.join(" ");
    Ok(
        match system::run_elevated(program, OsStr::new(&parameters), ELEVATED_PATIENCE)? {
            system::Elevated::Ended(code) => Elevated::Ended(code),
            system::Elevated::Declined => Elevated::Declined,
        },
    )
}

impl Facts {
    /// This computer's, for `needs`.
    fn read(needs: &Needs) -> Self {
        let mut gpu_preferences = BTreeMap::new();
        if let Some(larp) = unpacked(needs).map(|larp| larp.join(LARP_EXE))
            && let Ok(Some(value)) =
                system::registry_text(Hive::CurrentUser, GPU_PREFERENCES, larp.as_os_str())
        {
            gpu_preferences.insert(larp, value.to_string_lossy().into_owned());
        }
        let spaces = space(&needs.data_folder);
        let memory = system::memory();
        let processor = system::registry_text(
            Hive::LocalMachine,
            r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            OsStr::new("ProcessorNameString"),
        )
        .ok()
        .flatten()
        .map(|name| name.to_string_lossy().trim().to_owned())
        .filter(|name| !name.is_empty());
        // Windows on x86-64 asks the processor's features through CPUID; on another architecture
        // the x86-64 features do not apply and are unknown here.
        #[cfg(target_arch = "x86_64")]
        let features = Some(processor_features());
        #[cfg(not(target_arch = "x86_64"))]
        let features: Option<Vec<CpuFeature>> = None;
        Self {
            memory: memory.map(|memory| memory.total),
            threads: std::thread::available_parallelism()
                .ok()
                .and_then(|threads| u32::try_from(threads.get()).ok()),
            processor,
            cores: system::physical_cores(),
            features,
            space: spaces.downloads,
            shader_space: spaces.shaders,
            disk_free: spaces.data,
            system_folder: system::system_folder(),
            gpu_preferences,
            page_file: page_file(),
            gpu_scheduling: system::registry_number(
                Hive::LocalMachine,
                GRAPHICS_DRIVERS,
                OsStr::new("HwSchMode"),
            )
            .ok()
            .flatten(),
            game_mode: system::registry_number(
                Hive::CurrentUser,
                r"Software\Microsoft\GameBar",
                OsStr::new("AutoGameModeEnabled"),
            )
            .ok()
            .flatten()
            .map(|value| value != 0),
            windows_build: build(),
            commit_free: memory.map(|memory| memory.commit_available),
        }
    }
}

/// The processor features this process runs with on x86-64, from the CPUID instruction Rust's
/// standard library asks.
#[cfg(target_arch = "x86_64")]
fn processor_features() -> Vec<CpuFeature> {
    let mut features = Vec::new();
    if std::arch::is_x86_feature_detected!("avx2") {
        features.push(CpuFeature::Avx2);
    }
    if std::arch::is_x86_feature_detected!("bmi1") {
        features.push(CpuFeature::Bmi1);
    }
    if std::arch::is_x86_feature_detected!("bmi2") {
        features.push(CpuFeature::Bmi2);
    }
    if std::arch::is_x86_feature_detected!("fma") {
        features.push(CpuFeature::Fma);
    }
    if std::arch::is_x86_feature_detected!("lzcnt") {
        features.push(CpuFeature::Lzcnt);
    }
    if std::arch::is_x86_feature_detected!("movbe") {
        features.push(CpuFeature::Movbe);
    }
    if std::arch::is_x86_feature_detected!("f16c") {
        features.push(CpuFeature::F16c);
    }
    if std::arch::is_x86_feature_detected!("xsave") {
        features.push(CpuFeature::Xsave);
    }
    features
}

fn build() -> Option<u32> {
    let text = system::registry_text(
        Hive::LocalMachine,
        CURRENT_VERSION,
        OsStr::new("CurrentBuildNumber"),
    )
    .ok()??;
    text.to_str()?.trim().parse().ok()
}

fn ask(launcher: &Path) -> Result<Vec<Asked>, CardsError> {
    let (code, output) = run_reading(launcher, &[OsString::from(ASK)], PATIENCE)?;
    if code != 0 {
        return Err(CardsError::Crashed {
            status: exit_status(code),
        });
    }
    read(&output?)
}

fn read(output: &[u8]) -> Result<Vec<Asked>, CardsError> {
    let text = String::from_utf8_lossy(output);
    let json = text
        .lines()
        .find_map(|line| line.strip_prefix(MARK))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "there is no answer"))?;
    match serde_json::from_str(json).map_err(io::Error::from)? {
        Answer::Adapters(seen) => Ok(judge_answers(&seen)),
        Answer::Refused(reason) => Err(CardsError::Refused { reason }),
    }
}

/// Starts `program` in a job of its own and reads what it prints, for `patience` at the most. The
/// job ends with the call, and with it whatever the program left running.
fn run_reading(
    program: &Path,
    arguments: &[OsString],
    patience: Duration,
) -> Result<(u32, io::Result<Vec<u8>>), CardsError> {
    let start = Instant::now();
    let job = Job::new()?;
    let (reader, writer) = io::pipe()?;
    let input = File::open("NUL")?;
    let errors = OpenOptions::new().write(true).open("NUL")?;
    let process = job.start(&Command {
        program,
        arguments,
        environment: None,
        folder: None,
        input: input.as_handle(),
        output: writer.as_handle(),
        errors: errors.as_handle(),
    })?;
    drop(writer);
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = reader.take(LONGEST_ANSWER).read_to_end(&mut bytes);
        // Nobody waits for it any more when the program was too slow.
        drop(sender.send(read.map(|_| bytes)));
    });
    while !process.has_ended() {
        if start.elapsed() >= patience {
            // Dropping the job ends the process, however long a driver holds it.
            return Err(CardsError::Hung { after: patience });
        }
        thread::sleep(Duration::from_millis(5));
    }
    let code = process.exit_code()?;
    let output = receiver
        .recv_timeout(REST)
        .map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof))
        .and_then(|read| read);
    Ok((code, output))
}

/// An exit code as Rust writes a Windows one: a status of Windows in hex.
fn exit_status(code: u32) -> String {
    if code & 0x8000_0000 == 0 {
        format!("exit code: {code}")
    } else {
        format!("exit code: {code:#x}")
    }
}

/// The adapters larp could use, as cards: no software or remote adapter, and none without memory
/// of a maker other than AMD, NVIDIA or Intel.
fn judge_answers(seen: &Seen) -> Vec<Asked> {
    let old_runtime = seen.build.is_none_or(|build| build < FIRST_FULL_RUNTIME);
    seen.adapters
        .iter()
        .filter(|adapter| {
            let nobody =
                adapter.video_memory == 0 && Maker::of_vendor(adapter.vendor) == Maker::Other;
            !adapter.software && !adapter.remote && !nobody
        })
        .map(|adapter| asked(adapter, old_runtime))
        .collect()
}

fn asked(adapter: &SeenAdapter, old_runtime: bool) -> Asked {
    let maker = Maker::of_vendor(adapter.vendor);
    let answer = |value: Option<i32>| value.filter(|_| !old_runtime);
    let barycentrics = adapter.barycentrics.filter(|_| !old_runtime);
    let mut missing = Vec::new();
    let mut unknown = false;
    match barycentrics {
        Some(false) => missing.push(Feature::Barycentrics),
        Some(true) => {}
        None => unknown = true,
    }
    match answer(adapter.mesh_shader_tier) {
        Some(tier) if tier < MESH_SHADERS => missing.push(Feature::MeshShaders),
        Some(_) => {}
        None => unknown = true,
    }
    match answer(adapter.shader_model) {
        Some(model) if model < SHADER_MODEL_6_6 => missing.push(Feature::ShaderModel66),
        Some(_) => {}
        None => unknown = true,
    }
    let tier = answer(adapter.ray_tracing_tier);
    match tier {
        Some(tier) if tier < RAY_TRACING => missing.push(Feature::RayTracing),
        Some(_) => {}
        None => unknown = true,
    }
    let own = adapter
        .unified_memory
        .map_or(adapter.video_memory >= OWN_CARD_MEMORY, |shares| !shares);
    let kind = if own { Kind::Own } else { Kind::BuiltIn };
    Asked {
        card: Card {
            name: adapter.name.clone(),
            maker,
            kind,
            video_memory: adapter.video_memory,
            driver: driver(maker, adapter.driver),
            missing,
            full_ray_tracing: tier.is_some_and(|tier| tier >= FULL_RAY_TRACING),
            uuid: None,
        },
        unknown,
        partial: tier.is_some_and(|tier| (RAY_TRACING..FULL_RAY_TRACING).contains(&tier)),
        rebar: adapter.rebar,
        driver_date: adapter.driver_date.and_then(date_from_filetime),
        raw_driver: adapter.driver.filter(|version| *version != [0; 4]),
    }
}

/// The calendar day of a Windows FILETIME: 100 ns ticks since 1601-01-01 UTC.
fn date_from_filetime(ticks: u64) -> Option<Date> {
    const TICKS_PER_DAY: u64 = 864_000_000_000;
    /// Days from 1601-01-01 to 1970-01-01.
    const DAYS_TO_1970: u64 = 134_774;
    let days = ticks / TICKS_PER_DAY;
    civil_from_days(i64::try_from(days.checked_sub(DAYS_TO_1970)?).ok()?)
}

/// The calendar day `days` after 1970-01-01, after Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> Option<Date> {
    let z = days.checked_add(719_468)?;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_piece = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_piece + 2) / 5 + 1;
    let month = month_piece + if month_piece < 10 { 3 } else { -9 };
    let year = if month <= 2 { year + 1 } else { year };
    Some(Date {
        year: u16::try_from(year).ok().filter(|year| *year > 0)?,
        month: u8::try_from(month).ok()?,
        day: u8::try_from(day).ok()?,
    })
}

/// The driver in its maker's words: NVIDIA's number is `(build % 10) * 10000 + revision` of the
/// user-mode driver's version, written with two places after the point.
fn driver(maker: Maker, version: Option<[u16; 4]>) -> Driver {
    let (id, name) = match maker {
        Maker::Nvidia => (DriverId::Nvidia, "NVIDIA"),
        Maker::Amd => (DriverId::Other, "AMD"),
        Maker::Intel => (DriverId::Other, "Intel"),
        Maker::Other => (DriverId::Other, "other"),
    };
    let (version, number) = match (maker, version) {
        (Maker::Nvidia, Some([_, _, build, revision])) => {
            let number = u32::from(build % 10) * 10_000 + u32::from(revision);
            let (major, minor) = (number / 100, number % 100);
            (format!("{major}.{minor:02}"), [major, minor, 0])
        }
        (_, Some([a, b, c, d])) => (
            format!("{a}.{b}.{c}.{d}"),
            [u32::from(a), u32::from(b), u32::from(c)],
        ),
        (_, None) => (String::new(), [0; 3]),
    };
    Driver {
        id,
        name: name.to_owned(),
        version,
        number,
    }
}

fn asking_failed(error: CardsError) -> Problem {
    let reason = error.to_string();
    match error {
        CardsError::Crashed { status } => Problem::GraphicsDriverCrashed { status },
        CardsError::Hung { after } => Problem::GraphicsDriverHung { after },
        CardsError::Refused { reason } => Problem::GraphicsDriverRefused { reason },
        CardsError::NoVulkanLoader | CardsError::Ask(_) => Problem::CardsUnknown { reason },
    }
}

/// What the card itself makes of the start. There is no driver floor: larp names none on Windows.
fn judge(asked: &Asked) -> Vec<Problem> {
    let card = &asked.card;
    let mut problems = Vec::new();
    if !card.missing.is_empty() {
        problems.push(Problem::CardLacks {
            card: card.name.clone(),
            features: card.missing.clone(),
            old_driver: None,
        });
    }
    problems.extend(check::too_little_video_memory(card));
    if card.missing.is_empty() && asked.partial {
        problems.push(Problem::PartialRayTracing {
            card: card.name.clone(),
        });
    }
    problems.extend(check::low_video_memory(card));
    if asked.unknown {
        problems.push(Problem::CapabilitiesUnknown {
            card: card.name.clone(),
        });
    }
    problems.extend(driver_before_2025(asked));
    if asked.rebar == Some(false) {
        problems.push(Problem::ReBarOff);
    }
    problems
}

/// AMD and NVIDIA drivers from before 2025 report a first number below 32 (victory-bogdy's
/// advice rule); an Intel or other maker's driver has no such rule, and a version nobody gave is
/// no reason to advise.
fn driver_before_2025(asked: &Asked) -> Option<Problem> {
    if !matches!(asked.card.maker, Maker::Amd | Maker::Nvidia) {
        return None;
    }
    let major = asked.raw_driver?[0];
    (1..32).contains(&major).then(|| Problem::DriverBefore2025 {
        maker: asked.card.maker,
        found: asked.card.driver.version.clone(),
    })
}

/// What the chosen build's processor need makes of this computer: only features the build's own
/// documents name, and only where Windows could say which features the processor has.
fn processor_lacks(needs: &Needs, facts: &Facts) -> Option<Problem> {
    let have = facts.features.as_ref()?;
    let missing: Vec<CpuFeature> = needs
        .cpu_features
        .iter()
        .copied()
        .filter(|feature| !have.contains(feature))
        .collect();
    (!missing.is_empty()).then_some(Problem::ProcessorLacks { missing })
}

/// The picked card's family, as the presets name it.
fn family(card: Option<&Card>) -> Option<&'static str> {
    let card = card?;
    preset::Card {
        name: card.name.clone(),
        maker: CardMaker::of(card),
        video_memory: (card.video_memory > 0).then_some(card.video_memory),
    }
    .family()
}

/// The larp folder of `needs`, once a release is unpacked there.
fn unpacked(needs: &Needs) -> Option<&Path> {
    needs.larp.as_deref().filter(|larp| larp.is_dir())
}

/// What larp's unpacked package makes of the start: nothing before it is unpacked, so the first
/// Play, which brings it, stays open. Nothing of a folder that misses a part of the package runs.
fn about_larp(needs: &Needs, facts: &Facts, card: Option<&Card>, adapters: usize) -> Vec<Problem> {
    let Some(larp) = unpacked(needs) else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    let bin = larp.join(BIN);
    let missing: Vec<&'static str> = VISUAL_CPP
        .into_iter()
        .filter(|name| {
            let installed = facts
                .system_folder
                .as_ref()
                .is_some_and(|folder| folder.join(name).is_file());
            !bin.join(name).is_file() && !installed
        })
        .collect();
    if !missing.is_empty() {
        problems.push(Problem::NoVisualCppRuntime { missing });
    }
    let absent = PACKAGE.into_iter().find(|(path, folder)| {
        let path = larp.join(path);
        if *folder {
            !path.is_dir()
        } else {
            !path.is_file()
        }
    });
    if let Some((missing, _)) = absent {
        problems.push(Problem::IncompleteLarp { missing });
    }
    let exe = larp.join(LARP_EXE);
    // `needs` names a folder nobody proved only while a part of larp's package is missing there.
    let whole = absent.is_none() && VISUAL_CPP.iter().all(|name| bin.join(name).is_file());
    if let Some(card) = card.filter(|card| card.maker == Maker::Nvidia)
        && whole
        && let Some(heap) = shader_heap(&exe)
        && heap.found < HEAP_FLOOR
    {
        let wanted = if card.video_memory >= LARGE_HEAP_FROM {
            LARGE_HEAP
        } else {
            HEAP_FLOOR
        };
        problems.push(Problem::SmallShaderHeap {
            found: heap.found,
            wanted,
            larp: heap.ours.then(|| exe.clone()),
        });
    }
    let high_performance = facts.gpu_preferences.get(&exe).is_some_and(|value| {
        value
            .split(';')
            .any(|setting| setting.trim() == HIGH_PERFORMANCE)
    });
    if adapters > 1 && !high_performance {
        problems.push(Problem::NotHighPerformance { larp: exe });
    }
    problems
}

/// What Windows' own settings make of the start.
fn about_windows(facts: &Facts, card: Option<&Card>) -> Vec<Problem> {
    let mut problems = Vec::new();
    // Without the memory's size the least page file still counts.
    let wanted = COMMIT
        .saturating_sub(facts.memory.unwrap_or(COMMIT))
        .max(LEAST_PAGE_FILE);
    match facts.page_file {
        Some(PageFile::Off) => problems.push(Problem::PageFileOff),
        Some(PageFile::Fixed { maximum }) if maximum < wanted => {
            problems.push(Problem::SmallPageFile { maximum, wanted });
        }
        Some(PageFile::SystemManaged { free: Some(free) }) if free < PAGE_FILE_ROOM => {
            problems.push(Problem::PageFileDriveFull {
                free,
                wanted: PAGE_FILE_ROOM,
            });
        }
        Some(_) | None => {}
    }
    if facts.gpu_scheduling == Some(SCHEDULING_OFF) {
        problems.push(Problem::GpuSchedulingOff);
    }
    if facts.game_mode == Some(false) {
        problems.push(Problem::GameModeOff);
    }
    if let Some(free) = facts.commit_free
        && free < LEAST_COMMIT
    {
        problems.push(Problem::LowCommitRoom {
            free,
            needed: LEAST_COMMIT,
        });
    }
    if let Some(card) = card.filter(|card| card.maker == Maker::Nvidia) {
        let (oldest, wanted) = DLSS_DRIVER;
        if !card.driver.version.is_empty() && card.driver.number < oldest {
            problems.push(Problem::OldDriverForDlss {
                found: card.driver.version.clone(),
                wanted,
            });
        }
    }
    problems
}

/// The shader heap larp's `nv-profile` names, and whether larp's own profile holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Heap {
    found: u32,
    ours: bool,
}

/// Asks `larp`'s `nv-profile`, without administrator rights; `None` where it fails or names no
/// heap.
fn shader_heap(larp: &Path) -> Option<Heap> {
    let (code, output) =
        run_reading(larp, &[OsString::from("nv-profile")], NV_PROFILE_PATIENCE).ok()?;
    if code != 0 {
        return None;
    }
    read_heap(&String::from_utf8_lossy(&output.ok()?))
}

/// The first line that names the heap: `shader heap N MiB`, or the driver's own heap. A label
/// before it that is a full path rather than `larp.exe` names a profile other than larp's own.
fn read_heap(text: &str) -> Option<Heap> {
    for line in text.lines() {
        let (label, found) = if let Some((label, _)) = line.split_once(DRIVER_HEAP) {
            (label, DRIVER_HEAP_MIB)
        } else if let Some((label, rest)) = line.split_once("shader heap ") {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let unit = rest.strip_prefix(digits.as_str()).unwrap_or_default();
            let Ok(found) = digits.parse() else {
                continue;
            };
            if !unit.trim_start().starts_with("MiB") {
                continue;
            }
            (label, found)
        } else {
            continue;
        };
        return Some(Heap {
            found,
            ours: !label.contains(['\\', '/']),
        });
    }
    None
}

/// The bytes free where the data folder lies, or would lie, where the downloads go, and where the
/// shaders go: a junction at its `tools` may lead to another drive.
struct Spaces {
    downloads: Option<u64>,
    shaders: Option<u64>,
    data: Option<u64>,
}

fn space(data_folder: &Path) -> Spaces {
    let rest = data_folder
        .ancestors()
        .find_map(|folder| fs4::available_space(folder).ok());
    let elsewhere = drive(&data_folder.join(TOOLS))
        .filter(|tools| drive(data_folder).is_some_and(|data| data != *tools))
        .and_then(|drive| fs4::available_space(format!("{drive}:\\")).ok());
    if elsewhere.is_some() {
        Spaces {
            downloads: elsewhere,
            shaders: rest,
            data: rest,
        }
    } else {
        Spaces {
            downloads: rest,
            shaders: None,
            data: rest,
        }
    }
}

/// The letter of the drive `folder` leads to, or would lie on.
fn drive(folder: &Path) -> Option<char> {
    let place = folder
        .ancestors()
        .find_map(|folder| fs::canonicalize(folder).ok())?;
    match place.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some(char::from(letter).to_ascii_uppercase())
            }
            _ => None,
        },
        _ => None,
    }
}

/// How `PagingFiles` keeps the page files: one line each, `<path> <initial MB> <largest MB>`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Paging {
    Off,
    Fixed {
        maximum: u64,
    },
    /// `drive` is the drive's letter with its colon; `None` lets Windows choose it.
    Managed {
        drive: Option<String>,
    },
}

fn page_file() -> Option<PageFile> {
    let lines = system::registry_texts(
        Hive::LocalMachine,
        MEMORY_MANAGEMENT,
        OsStr::new("PagingFiles"),
    )
    .ok()??;
    let lines: Vec<String> = lines
        .iter()
        .map(|line| line.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    Some(match read_paging(&lines)? {
        Paging::Off => PageFile::Off,
        Paging::Fixed { maximum } => PageFile::Fixed { maximum },
        Paging::Managed { drive } => {
            let drive = drive.or_else(|| env::var("SystemDrive").ok());
            PageFile::SystemManaged {
                free: drive.and_then(|drive| fs4::available_space(format!("{drive}\\")).ok()),
            }
        }
    })
}

/// No line has no page file; `0 0` or no sizes has Windows size it, and a path on `?:` has Windows
/// choose its drive too. A line of another form is not read.
fn read_paging(lines: &[String]) -> Option<Paging> {
    let mut maximum = 0_u64;
    for line in lines {
        let mut words = line.split_whitespace();
        let Some(path) = words.next() else {
            continue;
        };
        let sizes: Vec<&str> = words.collect();
        let managed = match sizes.as_slice() {
            [] => true,
            [initial, largest] => {
                let initial: u64 = initial.parse().ok()?;
                let largest: u64 = largest.parse().ok()?;
                maximum = maximum.saturating_add(largest.saturating_mul(MIB));
                initial == 0 && largest == 0
            }
            _ => return None,
        };
        if managed {
            let letter = path.get(..2).filter(|drive| {
                let mut characters = drive.chars();
                characters
                    .next()
                    .is_some_and(|letter| letter.is_ascii_alphabetic())
                    && characters.next() == Some(':')
            });
            return Some(Paging::Managed {
                drive: letter.map(str::to_owned),
            });
        }
    }
    let any = lines.iter().any(|line| !line.trim().is_empty());
    Some(if any {
        Paging::Fixed { maximum }
    } else {
        Paging::Off
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn this_computers_missing_facts_stay_absent() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let needs = Needs {
            sandbox: crate::engine::hardware::Sandbox::Off,
            data_folder: folder.path().to_owned(),
            to_download: 0,
            for_shaders: 0,
            cpu_features: &[],
            larp: None,
        };
        let facts = Facts::read(&needs);
        // Values Windows answers are real numbers, never a placeholder of zero.
        assert!(facts.memory.is_some_and(|memory| memory > 0));
        assert!(facts.threads.is_some_and(|threads| threads > 0));
        assert!(facts.cores.is_some_and(|cores| cores > 0));
        assert!(
            facts
                .processor
                .as_deref()
                .is_some_and(|name| !name.is_empty())
        );
        assert!(facts.disk_free.is_some_and(|free| free > 0));
        assert!(facts.windows_build.is_some_and(|build| build > 0));
        assert!(facts.features.is_some());
        assert!(facts.commit_free.is_some());
        // A switch this machine's registry does not name stays absent, and its row does not fire.
        let problems = about_windows(&facts, None);
        assert_eq!(
            problems.contains(&Problem::GpuSchedulingOff),
            facts.gpu_scheduling == Some(SCHEDULING_OFF)
        );
        assert_eq!(
            problems.contains(&Problem::GameModeOff),
            facts.game_mode == Some(false)
        );
    }

    #[test]
    fn page_files_read_as_windows_keeps_them() {
        let cases = [
            (lines(&[]), Some(Paging::Off)),
            (lines(&[""]), Some(Paging::Off)),
            (
                lines(&["C:\\pagefile.sys 0 0"]),
                Some(Paging::Managed {
                    drive: Some("C:".to_owned()),
                }),
            ),
            (
                lines(&["D:\\pagefile.sys"]),
                Some(Paging::Managed {
                    drive: Some("D:".to_owned()),
                }),
            ),
            (
                lines(&["?:\\pagefile.sys"]),
                Some(Paging::Managed { drive: None }),
            ),
            (
                lines(&["C:\\pagefile.sys 4096 8192"]),
                Some(Paging::Fixed {
                    maximum: 8_589_934_592,
                }),
            ),
            (
                lines(&["C:\\pagefile.sys 1024 2048", "D:\\pagefile.sys 1024 4096"]),
                Some(Paging::Fixed {
                    maximum: 6_442_450_944,
                }),
            ),
            (
                lines(&["C:\\pagefile.sys 1024 2048", "D:\\pagefile.sys 0 0"]),
                Some(Paging::Managed {
                    drive: Some("D:".to_owned()),
                }),
            ),
            (lines(&["C:\\pagefile.sys 1024"]), None),
            (lines(&["C:\\pagefile.sys big 2048"]), None),
        ];
        for (given, expected) in cases {
            assert_eq!(read_paging(&given), expected, "{given:?}");
        }
    }

    #[test]
    fn the_heap_is_read_from_larps_own_line_and_a_full_path_names_another_profile() {
        let cases = [
            (
                "profile Larp (shader heap)\nlarp.exe: shader heap 2048 MiB\n",
                Some(Heap {
                    found: 2048,
                    ours: true,
                }),
            ),
            (
                "larp.exe: not set (the driver's 512 MiB)\n",
                Some(Heap {
                    found: 512,
                    ours: true,
                }),
            ),
            (
                "C:\\Games\\larp\\bin\\larp.exe: shader heap 512 MiB\n",
                Some(Heap {
                    found: 512,
                    ours: false,
                }),
            ),
            ("shader heap unknown\n", None),
            ("shader heap 1024 KiB\n", None),
            ("", None),
        ];
        for (text, expected) in cases {
            assert_eq!(read_heap(text), expected, "{text:?}");
        }
    }

    #[test]
    fn a_drivers_release_day_is_read_from_its_filetime() {
        // A real display adapter's record: DriverDate "1-18-2016", DriverDateData its FILETIME.
        let cases = [
            (
                0x01d1_5183_2c86_0000_u64,
                Some(Date {
                    year: 2016,
                    month: 1,
                    day: 18,
                }),
            ),
            (
                133_932_096_000_000_000,
                Some(Date {
                    year: 2025,
                    month: 6,
                    day: 1,
                }),
            ),
            (
                116_444_736_000_000_000,
                Some(Date {
                    year: 1970,
                    month: 1,
                    day: 1,
                }),
            ),
            // Before 1970: absent, never a guessed day.
            (0, None),
            (86_399_999_999_999, None),
        ];
        for (ticks, expected) in cases {
            assert_eq!(date_from_filetime(ticks), expected, "{ticks:#x}");
        }
    }

    #[test]
    fn nvidias_number_is_taken_from_the_user_mode_drivers_version() {
        let cases = [
            (
                Maker::Nvidia,
                Some([32, 0, 15, 7216]),
                "572.16",
                [572, 16, 0],
            ),
            (
                Maker::Nvidia,
                Some([31, 0, 16, 1205]),
                "612.05",
                [612, 5, 0],
            ),
            (
                Maker::Amd,
                Some([31, 0, 24027, 1012]),
                "31.0.24027.1012",
                [31, 0, 24027],
            ),
            (Maker::Intel, None, "", [0, 0, 0]),
        ];
        for (maker, version, words, number) in cases {
            let found = driver(maker, version);
            assert_eq!(
                (found.version.as_str(), found.number),
                (words, number),
                "{version:?}"
            );
        }
    }
}
