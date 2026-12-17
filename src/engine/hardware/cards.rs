//! The graphics cards, as a process of their own was told by the drivers.

use std::cmp::Reverse;
use std::io;
#[cfg(target_os = "linux")]
use std::io::Read;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::process::{Child, Command, Stdio};
#[cfg(target_os = "linux")]
use std::sync::mpsc;
#[cfg(target_os = "linux")]
use std::thread;
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::time::Instant;

use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
use super::{ASK, vulkan};

/// How long the drivers get. A laptop's sleeping card takes a few seconds to wake up.
pub(super) const PATIENCE: Duration = Duration::from_secs(8);
/// How long the answer may take to come out of the pipe once the process has ended.
pub(super) const REST: Duration = Duration::from_secs(1);
pub(super) const LONGEST_ANSWER: u64 = 1024 * 1024;

/// For the process that asks the drivers. A layer of another program would be asked too and may
/// hide a card, and the drivers would make folders for shaders in the person's home.
#[cfg(target_os = "linux")]
const QUIET: [(&str, &str); 3] = [
    ("VK_LOADER_LAYERS_DISABLE", "~implicit~"),
    ("MESA_SHADER_CACHE_DISABLE", "true"),
    ("__GL_SHADER_DISK_CACHE", "0"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub name: String,
    pub maker: Maker,
    pub kind: Kind,
    /// Bytes. For a card built into the processor this is the share of the computer's memory that
    /// its driver sets aside for it.
    pub video_memory: u64,
    pub driver: Driver,
    /// What larp does not start without and this card, or its driver, does not have.
    pub missing: Vec<Feature>,
    /// Without it larp starts, and places with indirect light stay dark.
    pub full_ray_tracing: bool,
    /// Vulkan's `deviceUUID`, which differs between two cards of one name.
    pub uuid: Option<[u8; 16]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Maker {
    Amd,
    Nvidia,
    Intel,
    Other,
}

impl Maker {
    pub(super) fn of_vendor(id: u32) -> Self {
        match id {
            0x1002 | 0x1022 => Self::Amd,
            0x10de => Self::Nvidia,
            0x8086 => Self::Intel,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// A card of its own, with its own memory.
    Own,
    /// Part of the processor.
    BuiltIn,
    /// Something in between, such as the card of a virtual machine.
    Other,
    /// No card: the processor draws.
    Software,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Driver {
    pub id: DriverId,
    pub name: String,
    /// The version in the driver's own words.
    pub version: String,
    /// The same in numbers.
    pub number: [u32; 3],
}

/// The drivers that get special treatment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DriverId {
    /// Mesa's driver for AMD cards.
    Radv,
    /// NVIDIA's own driver.
    Nvidia,
    /// Mesa's driver for Intel cards.
    Anv,
    Other,
}

/// What larp does not start without, in the order it finds out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Feature {
    Vulkan13,
    /// What vkd3d-proton needs to offer Direct3D 12 at all.
    Direct3D12,
    FeatureLevel12,
    Barycentrics,
    MeshShaders,
    ShaderModel66,
    RayTracing,
}

/// Why nobody knows which cards there are.
#[derive(Debug, thiserror::Error)]
pub enum CardsError {
    #[error("the Vulkan loader is not installed")]
    NoVulkanLoader,
    #[error("a graphics driver did not answer within {} s", .after.as_secs())]
    Hung { after: Duration },
    #[error("a graphics driver crashed while it was asked ({status})")]
    Crashed { status: String },
    #[error("the graphics drivers refused to list the cards: {reason}")]
    Refused { reason: String },
    #[error("the graphics drivers could not be asked: {0}")]
    Ask(#[from] io::Error),
}

impl Card {
    /// The variables that make DXVK and vkd3d-proton use this card and no other.
    ///
    /// vkd3d-proton has no choice of its own under Proton: it takes the card that DXVK hands it,
    /// told apart by the same number. Both also have a filter by name, `DXVK_FILTER_DEVICE_NAME` and
    /// `VKD3D_FILTER_DEVICE_NAME`: Wine gives the cards other names than [`Card::name`], and a name
    /// that fits none leaves the game without any card.
    #[must_use]
    pub fn pin(&self) -> Vec<(&'static str, String)> {
        let uuid = self.uuid.map(|uuid| {
            let digits = format!("{:032x}", u128::from_be_bytes(uuid));
            ("DXVK_FILTER_DEVICE_UUID", digits)
        });
        // AMD's own driver can be installed beside Mesa's and then shows the same card a second
        // time, under the same number.
        let radv = (self.driver.id == DriverId::Radv).then(|| ("AMD_VULKAN_ICD", "RADV".into()));
        uuid.into_iter().chain(radv).collect()
    }

    /// Whether larp starts on it, as far as its features decide.
    fn can_run(&self) -> bool {
        self.missing.is_empty()
    }
}

/// The card for the game: one of its own before one built into the processor, then one that can run
/// larp, then the one with more memory. Software is never picked.
#[must_use]
pub fn pick(cards: &[Card]) -> Option<&Card> {
    let order = |card: &&Card| {
        let kind = match card.kind {
            Kind::Own => 0,
            Kind::BuiltIn => 1,
            Kind::Other | Kind::Software => 2,
        };
        (
            kind,
            !card.can_run(),
            Reverse(card.video_memory),
            card.driver.id != DriverId::Radv,
            // Two equal cards: the same one at every start.
            card.uuid,
        )
    };
    cards
        .iter()
        .filter(|card| card.kind != Kind::Software)
        .min_by_key(order)
}

/// Asks the graphics drivers for every card they know. `launcher` is this program, started a second
/// time with [`ASK`]: a driver that crashes or hangs takes only that process with it.
///
/// Blocks, for 9 s at the most.
///
/// # Errors
///
/// [`CardsError`] says whether a driver is to blame.
#[cfg(target_os = "linux")]
pub fn cards(launcher: &Path) -> Result<Vec<Card>, CardsError> {
    let start = Instant::now();
    let mut child = Command::new(launcher)
        .arg(ASK)
        .envs(QUIET)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let (sender, receiver) = mpsc::channel();
    if let Some(output) = child.stdout.take() {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = output.take(LONGEST_ANSWER).read_to_end(&mut bytes);
            // Nobody waits for it any more when the driver was too slow.
            drop(sender.send(read.map(|_| bytes)));
        });
    }
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= PATIENCE {
            abandon(child);
            return Err(CardsError::Hung { after: PATIENCE });
        }
        thread::sleep(Duration::from_millis(5));
    };
    if !status.success() {
        return Err(CardsError::Crashed {
            status: status.to_string(),
        });
    }
    let bytes = receiver
        .recv_timeout(REST)
        .map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof))??;
    vulkan::read(&bytes)
}

/// Ends a process beside the caller: a driver may hold it inside the kernel, where not even a kill
/// ends it at once.
#[cfg(target_os = "linux")]
pub(super) fn abandon(mut child: Child) {
    thread::spawn(move || {
        child.kill()?;
        child.wait()
    });
}
