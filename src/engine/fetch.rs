//! Brings one version of a program into the data folder: download, check, unpack, switch.
//!
//! A version lies in `tools/<name>/<version>/`, and that folder appears with one rename after
//! everything in it was checked and written to the disk. What is still being worked on lies beside
//! it in `.<version>.work/`, where the next call goes on from it after a cut line or a kill.

mod download;
#[cfg(any(target_os = "linux", windows))]
mod mods;
mod multipart;
#[cfg(any(target_os = "linux", windows))]
pub(crate) use mods::mod_files_many;
#[cfg(test)]
pub(super) use record::fault;
#[cfg(any(target_os = "linux", windows))]
pub(super) use record::remove_unchanged;
pub(super) use record::remove_version;
#[cfg(any(target_os = "linux", windows))]
pub(super) use record::{Hasher, read_pieces};
pub(crate) mod record;
#[cfg(unix)]
pub(crate) mod system;
#[cfg(windows)]
#[path = "fetch/system/windows.rs"]
pub(crate) mod system;
#[cfg(all(test, windows))]
pub(super) use system::flushed;
#[cfg(windows)]
pub(super) use system::{flush as flush_tree, flush_file};
pub(crate) mod unpack;

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::engine::list::is_local_host;
use crate::engine::state::{self, DataFolder};

pub use record::{ParseSha256Error, Sha256};

const TOOLS_FOLDER: &str = "tools";
const LONGEST_NAME: usize = 100;
const ALTERNATE: &str = ".next@";
const KEPT: &str = ".kept-";
const DOWNLOAD: &str = "download";
const SOURCE: &str = "source.json";
/// The folder in the work on a version where it is unpacked, and where the one it replaces lies
/// after an exchange.
pub(super) const NEW: &str = "new";
/// The folder in the work on a version where the one it replaces lies on a system without an
/// exchange.
pub(super) const OLD: &str = "old";
/// Every file a call puts beside those two, the ones that a rename finishes included.
#[cfg(any(target_os = "linux", windows))]
pub(super) const WORK_FILES: [&str; 6] = [
    DOWNLOAD,
    SOURCE,
    "source.new",
    multipart::PIECE,
    multipart::PIECE_SOURCE,
    "piece.new",
];

/// One version of one program, as its maker published it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The folder below `tools/`, and the version's folder in that. Both are plain names of ASCII
    /// letters, digits, `.`, `-`, `_` and `+`.
    pub name: String,
    pub version: String,
    /// HTTPS addresses of the same file, tried in this order.
    pub addresses: Vec<String>,
    /// The size of the download in bytes.
    pub size: u64,
    pub sha256: Sha256,
    pub kind: Kind,
    /// The space the version takes beside the download, for the check before it: what the archive
    /// unpacks to, and nothing for a [`Kind::File`].
    pub unpacked_size: u64,
}

/// What the downloaded file is, and so what the version's folder holds afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// The file itself, under this name.
    File {
        name: String,
    },
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
    /// One member of a Microsoft cabinet file, under a name of the caller's, with its own size and
    /// SHA-256.
    CabinetMember {
        member: String,
        name: String,
        size: u64,
        sha256: Sha256,
    },
}

/// A maker's package. Even a checksum from that maker is not a signed-list pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unpinned {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) alternate: bool,
    /// Whether this is the larp from the repository link a person named: its hosts and redirects
    /// are checked. A build of the signed list is downloaded with no address check of ours.
    pub(crate) own_source: bool,
    pub(crate) download: Download,
    pub(crate) sums: Option<Sums>,
    pub(crate) size: u64,
    pub(crate) archive: Archive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Download {
    Single(String),
    Split(Split),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Split {
    pub(crate) name: String,
    pub(crate) parts: Vec<Asset>,
}

/// The maker's own list of SHA-256 sums, and the archive's name in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sums {
    pub(crate) list: Asset,
    pub(crate) archive: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asset {
    pub(crate) address: String,
    pub(crate) size: u64,
}

pub(crate) const MAX_TEXT: u64 = 1 << 20;

/// The kinds of [`Kind`] that unpack into folders the unpacking rules judge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Archive {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
}

impl Archive {
    fn kind(self) -> Kind {
        match self {
            Self::Zip => Kind::Zip,
            Self::Tar => Kind::Tar,
            Self::TarGz => Kind::TarGz,
            Self::TarXz => Kind::TarXz,
            Self::TarZst => Kind::TarZst,
        }
    }
}

/// What to do with a version that is there already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    /// Take it as it is.
    Trust,
    /// Read every file of it, and fetch it anew when one was changed or deleted.
    Check,
}

/// How far a call is. A download that starts over goes back to 0 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub step: Step,
    /// Bytes done in this step.
    pub done: u64,
    /// Bytes this step has in all.
    pub total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Downloading,
    /// The connection was lost or never made, and the next try follows after a pause.
    Waiting,
    Checking,
    Unpacking,
}

/// Ends a running [`fetch`] from any thread; every clone belongs to the same call.
#[derive(Debug, Clone, Default)]
pub struct Cancel(watch::Sender<bool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    pub(crate) async fn cancelled(&self) {
        // The sender lives in `self`, so the wait ends only with the value.
        if let Err(_closed) = self.0.subscribe().wait_for(|cancelled| *cancelled).await {}
    }
}

/// Leaves the package complete under `tools/` in the judged data folder and gives the folder that
/// holds its files.
///
/// The call blocks until then, so it belongs on a thread of its own, outside any async runtime;
/// `progress` is called on that thread. A version that is complete already needs no network. After
/// an error or a kill the version that was there before is still in place (on a system that cannot
/// exchange folders, a kill between its two renames leaves it in the work folder, where the next
/// call puts it back), and the next call goes on from the bytes that were loaded.
pub fn fetch(
    data_folder: &DataFolder,
    package: &Package,
    existing: Existing,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, FetchError> {
    fetch_with(
        &Conduct::RELEASED,
        data_folder.path(),
        package,
        existing,
        cancel,
        progress,
    )
}

/// Whether the package is complete in the data folder as [`Existing::Trust`] takes it, so that
/// [`fetch`] would need no network for it. Changes nothing.
pub fn is_complete(data_folder: &Path, package: &Package) -> bool {
    is_complete_in(&data_folder.join(TOOLS_FOLDER), package)
}

/// As [`is_complete`], in this tools folder.
pub(crate) fn is_complete_in(tools: &Path, package: &Package) -> bool {
    let job = package.job();
    let version = tools.join(job.name).join(job.version);
    job.check().is_ok() && record::made_from(&version, &job).is_some()
}

/// How much of `package` is in the data folder: all of it when the version is complete, else the
/// bytes of an unfinished download that [`fetch`] would go on from. Reads, and changes nothing.
pub fn have(data_folder: &Path, package: &Package) -> u64 {
    have_in(&data_folder.join(TOOLS_FOLDER), package)
}

/// As [`have`], in this tools folder.
pub(crate) fn have_in(tools: &Path, package: &Package) -> u64 {
    let job = package.job();
    if job.check().is_err() {
        return 0;
    }
    if is_complete_in(tools, package) {
        return package.size;
    }
    download::kept(&job, &Places::in_folder(tools.join(job.name), job.version))
}

/// A maker can replace the package without changing its tag. Only the installed record
/// selects which of the two folders is live, including after an interrupted replacement.
pub(crate) fn build_slot(version: &str, alternate: bool) -> String {
    if alternate {
        format!("{ALTERNATE}{version}")
    } else {
        version.to_owned()
    }
}

/// The version an alternate slot's folder name holds, when it is one.
#[cfg(windows)]
pub(crate) fn alternate_version(name: &OsStr) -> Option<&str> {
    name.to_str()?.strip_prefix(ALTERNATE)
}

/// The files folder of a version by where its executable's path starts: there or at the one folder
/// in it.
#[cfg(any(target_os = "linux", windows))]
fn files_of(root: &Path) -> Option<&Path> {
    let is_files = |folder: &&Path| folder.ends_with(record::FILES_FOLDER);
    root.parent()
        .filter(is_files)
        .or_else(|| Some(root).filter(is_files))
}

/// A file that a person put into one of `folders`, places below the `root` the executable's path
/// starts at, and that is no part of the version there.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn added(
    root: &Path,
    folders: impl IntoIterator<Item = PathBuf>,
) -> io::Result<Option<PathBuf>> {
    let Some(files) = files_of(root) else {
        return Ok(None);
    };
    let (Some(version), Ok(inside)) = (files.parent(), root.strip_prefix(files)) else {
        return Ok(None);
    };
    let folders = folders.into_iter().map(|folder| inside.join(folder));
    record::added(version, folders.collect())
}

/// The files folder of the other of the two folders [`build_slot`] names for a version, by the
/// root in the one.
#[cfg(target_os = "linux")]
pub(crate) fn other_files(root: &Path) -> Option<PathBuf> {
    let folder = files_of(root)?.parent()?;
    let slot = folder.file_name()?.to_str()?;
    let other = slot
        .strip_prefix(ALTERNATE)
        .map_or_else(|| build_slot(slot, true), str::to_owned);
    Some(folder.with_file_name(other).join(record::FILES_FOLDER))
}

pub(crate) fn complete_files(folder: &Path, sha256: Sha256) -> Option<PathBuf> {
    let files = folder.join(record::FILES_FOLDER);
    if !fs::symlink_metadata(folder).ok()?.is_dir()
        || !fs::symlink_metadata(&files).ok()?.is_dir()
        || record::read(folder)?.sha256 != sha256
    {
        return None;
    }
    Some(files)
}

/// Whether every entry the version's record names is still below its files folder, a file of the
/// recorded size, a folder or a link to the recorded target. Reads names and sizes only, never a
/// file's bytes.
pub(crate) fn fits_record(version: &Path) -> bool {
    record::fits_record(version)
}

/// The files folder of the version of `name` that lies complete in `data_folder`.
#[cfg(windows)]
pub(crate) fn unpacked(data_folder: &Path, name: &str, version: &str) -> Option<PathBuf> {
    let folder = data_folder.join(TOOLS_FOLDER).join(name).join(version);
    record::fits_record(&folder).then(|| folder.join(record::FILES_FOLDER))
}

/// An explicit reinstall still downloads the archive. Keep the previous path only if the
/// download agrees and every file it would place is already there unchanged.
pub(crate) fn same_build(
    current: &Path,
    candidate: &Path,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<bool, FetchError> {
    let Some(record) = record::read(candidate) else {
        return Ok(false);
    };
    let mut reporter = Reporter::new(cancel, progress, Conduct::RELEASED.report_every);
    record::unchanged(
        &current.join(record::FILES_FOLDER),
        &record.entries,
        &mut reporter,
    )
}

/// How patient a call is. Only a test build has the door to a server without HTTPS.
#[derive(Debug, Clone)]
pub(crate) struct Conduct {
    /// How long a server may send nothing before the connection counts as cut.
    silence: Duration,
    connect: Duration,
    /// The pauses between the tries, so there is one more try than pauses.
    pauses: [Duration; 2],
    report_every: Duration,
    #[cfg(test)]
    door: Option<std::net::SocketAddr>,
    /// A proxy a test gives the client by hand; the released program reads the environment.
    #[cfg(test)]
    pub(crate) proxy: Option<Proxy>,
}

impl Conduct {
    pub(crate) const RELEASED: Self = Self {
        silence: Duration::from_secs(30),
        connect: Duration::from_secs(15),
        pauses: [Duration::from_secs(1), Duration::from_secs(4)],
        report_every: Duration::from_millis(100),
        #[cfg(test)]
        door: None,
        #[cfg(test)]
        proxy: None,
    };

    /// A quick conduct that also asks the test server at `door`, for the tests of other parts.
    #[cfg(test)]
    pub(crate) fn through(door: std::net::SocketAddr) -> Self {
        Self {
            silence: Duration::from_secs(60),
            connect: Duration::from_secs(60),
            pauses: [Duration::from_millis(1), Duration::from_millis(2)],
            report_every: Duration::ZERO,
            door: Some(door),
            proxy: None,
        }
    }
}

/// The proxies the environment names for HTTPS requests. Which of them a request goes through is
/// reqwest's own reading; this holds every host it could take, whether reqwest takes it or not.
/// One too many is harmless, because behind any proxy a link's host is judged before the request.
#[derive(Debug, Clone)]
pub(crate) struct Proxy {
    hosts: Vec<String>,
    /// The proxy a test gives its client by hand; the released program's client reads its own.
    #[cfg(test)]
    by_hand: reqwest::Proxy,
}

impl Proxy {
    /// Nothing when no variable names a host: without its feature `system-proxy`, reqwest takes a
    /// proxy for HTTPS from these variables alone.
    #[cfg(not(test))]
    pub(crate) fn from_environment() -> Option<Self> {
        let hosts: Vec<String> = ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
            .into_iter()
            .filter_map(|name| std::env::var(name).ok())
            .filter_map(|address| Self::host_of(&address).map(str::to_owned))
            .collect();
        (!hosts.is_empty()).then_some(Self { hosts })
    }

    /// The proxy a test gives its client by hand, at `address`; `bypass` is its `NO_PROXY` list.
    #[cfg(test)]
    pub(crate) fn by_hand(address: &str, bypass: Option<&str>) -> Self {
        Self {
            hosts: Self::host_of(address)
                .map(str::to_owned)
                .into_iter()
                .collect(),
            by_hand: reqwest::Proxy::all(address)
                .expect("a proxy address")
                .no_proxy(bypass.and_then(reqwest::NoProxy::from_string)),
        }
    }

    /// The host in a proxy's address, spelled as it is there, because the resolver is asked for
    /// that spelling. It is never asked for an IP address, so an IPv6 one need not come out whole.
    fn host_of(address: &str) -> Option<&str> {
        let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
        let authority = rest.split(['/', '?', '#']).next()?;
        let host = authority.rsplit('@').next()?.split(':').next()?;
        (!host.is_empty()).then_some(host)
    }

    /// Adds the proxy a test gave by hand to `builder`.
    #[cfg(test)]
    pub(crate) fn configure(&self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        builder.proxy(self.by_hand.clone())
    }
}

/// Whether a request for `host` that a proxy may carry must not be sent: a local name or address,
/// or a name with any local address, because the proxy picks which one it connects to. A name this
/// computer cannot resolve is not refused, because behind a proxy only the proxy may know it.
pub(crate) async fn refuses_host(host: &str) -> bool {
    refuses_host_when(host, look_up(host.to_owned())).await
}

async fn refuses_host_when(
    host: &str,
    addresses: impl Future<Output = io::Result<Vec<SocketAddr>>>,
) -> bool {
    is_local_host(host)
        || addresses
            .await
            .is_ok_and(|addresses| addresses.iter().any(is_local))
}

/// The addresses the system gives for `host`. The lookup itself cannot be ended, so it runs on a
/// thread of its own and the caller can stop waiting for it.
async fn look_up(host: String) -> io::Result<Vec<SocketAddr>> {
    tokio::task::spawn_blocking(move || {
        (host.as_str(), 0_u16)
            .to_socket_addrs()
            .map(Iterator::collect)
    })
    .await
    .map_err(io::Error::other)?
}

fn is_local(address: &SocketAddr) -> bool {
    is_local_host(&address.ip().to_string())
}

/// What every refusal of a host that names this computer or a private network says, so that the
/// release lookup can tell it from a network that is down.
pub(crate) const PRIVATE_NETWORK: &str = "this computer or a private network";

/// Resolves host names through the system and drops every address that names this computer or a
/// private network: a public name that resolves only there is refused where the connection is
/// made. The release lookup and downloads of the larp from a person's repository connect through
/// it. Behind a proxy the resolver is asked for the proxy's own host, which is reachable however
/// it resolves, and for a host `NO_PROXY` sends straight; the link's host itself is judged before
/// the request instead.
#[derive(Debug, Clone)]
pub(crate) struct PublicResolver {
    /// The hosts that resolve without the public check.
    proxies: Vec<String>,
}

impl PublicResolver {
    /// The resolver for requests that may go through `proxy`: its hosts resolve however they name
    /// this computer or a private network, and every other host is checked.
    pub(crate) fn behind(proxy: Option<&Proxy>) -> Self {
        Self {
            proxies: proxy.map_or_else(Vec::new, |proxy| proxy.hosts.clone()),
        }
    }
}

impl reqwest::dns::Resolve for PublicResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let is_proxy = self
            .proxies
            .iter()
            .any(|proxy| proxy.eq_ignore_ascii_case(&host));
        Box::pin(async move {
            let refused = |detail: String| -> Box<dyn std::error::Error + Send + Sync> {
                Box::new(io::Error::new(ErrorKind::PermissionDenied, detail))
            };
            if !is_proxy && is_local_host(&host) {
                return Err(refused(format!("the host names {PRIVATE_NETWORK}")));
            }
            let looked = look_up(host)
                .await
                .map_err(|error| refused(error.to_string()))?;
            if is_proxy {
                return Ok(Box::new(looked.into_iter()) as reqwest::dns::Addrs);
            }
            let public: Vec<SocketAddr> = looked
                .into_iter()
                .filter(|address| !is_local(address))
                .collect();
            if public.is_empty() {
                return Err(refused(format!(
                    "the host only resolves to {PRIVATE_NETWORK}"
                )));
            }
            Ok(Box::new(public.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

pub(crate) fn fetch_with(
    conduct: &Conduct,
    data_folder: &Path,
    package: &Package,
    existing: Existing,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, FetchError> {
    let given = data_folder.join(TOOLS_FOLDER);
    // A person's link to a folder on another drive is followed once, so the whole call stays in
    // the folder it found.
    let tools = if cfg!(unix) && given.is_symlink() {
        state::resolve(&given)
    } else {
        given
    };
    fetch_in(conduct, &tools, package, existing, cancel, progress)
}

/// As [`fetch_with`], into this tools folder, which is made when it is not there.
pub(crate) fn fetch_in(
    conduct: &Conduct,
    tools: &Path,
    package: &Package,
    existing: Existing,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, FetchError> {
    let destination = Destination::Pinned(existing);
    run(
        conduct,
        tools,
        &package.job(),
        destination,
        cancel,
        progress,
    )
    .map(|(files, _)| files)
}

#[derive(Clone, Copy)]
enum Destination {
    Pinned(Existing),
    Maker { alternate: bool },
}

/// A complete version without a signed digest cannot stand in for the release being installed.
/// Fetch into the inactive folder below `tools`; the caller publishes it only after checking the
/// layout.
pub(crate) fn fetch_unpinned(
    conduct: &Conduct,
    tools: &Path,
    build: &Unpinned,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<(PathBuf, Sha256), FetchError> {
    let (addresses, split) = match &build.download {
        Download::Single(address) => (std::slice::from_ref(address), None),
        Download::Split(split) => ([].as_slice(), Some(split)),
    };
    let job = Job {
        name: &build.name,
        version: &build.version,
        addresses,
        split,
        sums: build.sums.as_ref(),
        size: build.size,
        sha256: None,
        own_source: build.own_source,
        kind: build.archive.kind(),
        // At least the archive itself; a disk that fills while unpacking says so then.
        unpacked_size: build.size,
    };
    let destination = Destination::Maker {
        alternate: build.alternate,
    };
    run(conduct, tools, &job, destination, cancel, progress)
}

fn run(
    conduct: &Conduct,
    tools: &Path,
    job: &Job<'_>,
    destination: Destination,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Progress),
) -> Result<(PathBuf, Sha256), FetchError> {
    job.check()?;
    let mut reporter = Reporter::new(cancel, progress, conduct.report_every);
    let mut places = Places::make(tools, job)?;
    let _claim = VersionClaim::acquire(&places, job)?;
    match destination {
        Destination::Pinned(existing) => {
            places.undo_half_switch()?;
            if let Some(sum) = job.sha256
                && record::holds(&places.version, job, existing, &mut reporter)?
            {
                places.clear_work();
                return Ok((places.files(), sum));
            }
        }
        Destination::Maker { alternate } => {
            places.version = places.folder.join(build_slot(job.version, alternate));
        }
    }
    make_folder(&places.work)?;
    // Read first: a list that cannot be had or read costs no archive.
    let listed = match job.sums {
        Some(sums) => multipart::listed(conduct, job, sums, &places, &mut reporter)?,
        None => None,
    };
    let sha256 = match job.split {
        Some(split) => multipart::join(conduct, job, split, &places, &mut reporter)?,
        None => download::download(conduct, job, &places, &mut reporter)?,
    };
    if let (Some(sums), Some(expected)) = (job.sums, listed)
        && sha256 != expected
    {
        places.clear_work();
        return Err(FetchError::WrongSha256 {
            address: sums.archive.clone(),
            expected,
            found: sha256,
        });
    }
    if let Err(error) = unpack_and_switch(job, sha256, &places, &mut reporter) {
        if job.sha256.is_none() {
            places.clear_work();
        } else if let Err(_leftover) = places.clear_unpacked() {
        }
        return Err(error);
    }
    places.clear_work();
    Ok((places.files(), sha256))
}

/// `sha256` is the download's own, as the download proved or measured it.
fn unpack_and_switch(
    job: &Job<'_>,
    sha256: Sha256,
    places: &Places,
    reporter: &mut Reporter<'_>,
) -> Result<(), FetchError> {
    let entries = unpack::unpack(job, sha256, places, reporter)?;
    record::write(&places.new, &job.kind, sha256, entries)?;
    flush(&places.new, reporter)?;
    reporter.check_cancel()?;
    // Nothing starts from either meanwhile: a build's folder that is replaced is not in use, and one
    // without a readable record is not complete. That one stays aside, whoever put its files there.
    if job.sha256.is_none() || record::read(&places.version).is_none() {
        places.set_aside(&places.version)?;
    }
    places.switch()
}

/// What the work on one version needs, from a [`Package`] or an [`Unpinned`] build.
#[derive(Debug)]
struct Job<'a> {
    name: &'a str,
    version: &'a str,
    addresses: &'a [String],
    split: Option<&'a Split>,
    sums: Option<&'a Sums>,
    size: u64,
    /// What the download has to prove; nothing for an [`Unpinned`] build.
    sha256: Option<Sha256>,
    /// Whether this is the larp from a person's repository link, whose hosts are checked.
    own_source: bool,
    kind: Kind,
    unpacked_size: u64,
}

impl Package {
    fn job(&self) -> Job<'_> {
        Job {
            name: &self.name,
            version: &self.version,
            addresses: &self.addresses,
            split: None,
            sums: None,
            size: self.size,
            sha256: Some(self.sha256),
            own_source: false,
            kind: self.kind.clone(),
            unpacked_size: self.unpacked_size,
        }
    }
}

impl Job<'_> {
    fn check(&self) -> Result<(), FetchError> {
        let file_name = match &self.kind {
            Kind::File { name } | Kind::CabinetMember { name, .. } => Some(name.as_str()),
            Kind::Zip | Kind::Tar | Kind::TarGz | Kind::TarXz | Kind::TarZst => None,
        };
        for name in [self.name, self.version].into_iter().chain(file_name) {
            if !is_plain_name(name) {
                return Err(FetchError::BadName {
                    name: name.to_owned(),
                });
            }
        }
        if self.addresses.is_empty() && self.split.is_none_or(|split| split.parts.is_empty()) {
            return Err(FetchError::NoAddress {
                name: self.name.to_owned(),
            });
        }
        Ok(())
    }
}

/// Whether the name is one path component on every system, and none of the dotted names the work
/// on a version uses.
pub(crate) fn is_plain_name(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b".-_+".contains(&byte);
    !name.is_empty()
        && name.len() <= LONGEST_NAME
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name.bytes().all(allowed)
}

/// Whether a folder of this name holds the work on a version. That of a build holds nothing but what
/// this launcher downloaded and unpacked: a version that a build's replaces never comes into it.
pub(super) fn is_work(name: &OsStr) -> bool {
    worked_on(name).is_some()
}

/// The version whose work a folder of this name holds. No other part makes one with such a name
/// beside a version.
pub(super) fn worked_on(name: &OsStr) -> Option<&str> {
    name.to_str()
        .and_then(|name| name.strip_prefix('.')?.strip_suffix(".work"))
        .filter(|version| is_plain_name(version))
}

/// Moves `folder`, a version whole or in part, to a name of its own beside `version`, which no
/// start and no download takes for one, and gives it.
pub(super) fn set_aside(folder: &Path, version: &Path) -> io::Result<PathBuf> {
    let name = version.file_name().unwrap_or_default();
    let mut number = 1_u32;
    let aside = loop {
        let aside = version.with_file_name(kept_name(number, name));
        match fs::symlink_metadata(&aside) {
            Err(error) if error.kind() == ErrorKind::NotFound => break aside,
            Err(error) => return Err(error),
            Ok(_) => number = number.saturating_add(1),
        }
    };
    #[cfg(test)]
    fault::point()?;
    rename_raw(folder, &aside)?;
    Ok(aside)
}

/// The `number`th name for what is set aside beside `name`.
pub(super) fn kept_name(number: u32, name: &OsStr) -> OsString {
    let mut kept = OsString::from(format!("{KEPT}{number}@"));
    kept.push(name);
    kept
}

/// The name a folder had before [`set_aside`] gave it this one.
#[cfg(any(target_os = "linux", windows))]
pub(super) fn name_before(aside: &OsStr) -> Option<&str> {
    let (number, name) = aside.to_str()?.strip_prefix(KEPT)?.split_once('@')?;
    number.parse::<u32>().is_ok().then_some(name)
}

/// Where one version and the work on it lie.
#[derive(Debug, Clone)]
struct Places {
    /// `tools/<name>/`
    folder: PathBuf,
    version: PathBuf,
    lock: PathBuf,
    work: PathBuf,
    download: PathBuf,
    source: PathBuf,
    /// The version while it is being unpacked.
    new: PathBuf,
    /// The version before, between the two renames of a system that cannot exchange folders.
    old: PathBuf,
}

impl Places {
    /// Makes the folders down to `tools/<name>/`, but never the data folder: one that is gone lies
    /// on a drive that is not there.
    fn make(tools: &Path, job: &Job<'_>) -> Result<Self, FetchError> {
        make_folder(tools)?;
        let folder = tools.join(job.name);
        make_folder(&folder)?;
        Ok(Self::in_folder(folder, job.version))
    }

    fn in_folder(folder: PathBuf, version: &str) -> Self {
        let work = folder.join(format!(".{version}.work"));
        Self {
            version: folder.join(version),
            lock: folder.join(format!(".{version}.lock")),
            download: work.join(DOWNLOAD),
            source: work.join(SOURCE),
            new: work.join(NEW),
            old: work.join(OLD),
            work,
            folder,
        }
    }

    fn files(&self) -> PathBuf {
        self.version.join(record::FILES_FOLDER)
    }

    /// Puts the version before back when a kill fell between the two renames of
    /// [`system::exchange`].
    fn undo_half_switch(&self) -> Result<(), FetchError> {
        if exists(&self.version)? || !exists(&self.old)? {
            return Ok(());
        }
        rename_raw(&self.old, &self.version).map_err(|source| on_disk(&self.version, source))
    }

    /// Moves `folder`, a version whole or in part, to a name of its own beside the version, where
    /// a build's is cleared as every other one is and what a person put into any stays.
    fn set_aside(&self, folder: &Path) -> Result<(), FetchError> {
        if !exists(folder)? {
            return Ok(());
        }
        set_aside(folder, &self.version)
            .map(drop)
            .map_err(|source| on_disk(folder, source))
    }

    fn switch(&self) -> Result<(), FetchError> {
        if exists(&self.version)? {
            system::exchange(&self.new, &self.version, &self.old)
        } else {
            rename_raw(&self.new, &self.version)
        }
        .and_then(|()| system::flush_names(&self.folder))
        .map_err(|source| on_disk(&self.version, source))
    }

    /// Clears what was unpacked, and the version that the switch took out of its place, which lies
    /// there from then on, also after a kill. That one goes by its record, and what a person put
    /// into it is set aside. The files of an unpacking that was cut off are all this launcher's.
    fn clear_unpacked(&self) -> Result<(), FetchError> {
        // Between the two renames of [`system::exchange`] it is the only one.
        let replaced = exists(&self.version)?.then_some(&self.old);
        for folder in [Some(&self.new), replaced].into_iter().flatten() {
            if !exists(folder)? {
                continue;
            }
            if record::is_cut_off(folder).map_err(|source| on_disk(folder, source))? {
                remove_folder(folder)?;
                continue;
            }
            record::remove_version(folder).map_err(|source| on_disk(folder, source))?;
            self.set_aside(folder)?;
        }
        Ok(())
    }

    /// Deletes what is left of the work. The version is complete by then, and a leftover is
    /// deleted at the next call, so a failure here is none of the caller's.
    fn clear_work(&self) {
        if self.clear_unpacked().is_ok()
            && let Err(_leftover) = remove_tree_raw(&self.work)
        {}
    }
}

/// The claim on one version, let go when the call or its process ends.
#[derive(Debug)]
struct VersionClaim(File);

impl VersionClaim {
    fn acquire(places: &Places, job: &Job<'_>) -> Result<Self, FetchError> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&places.lock)
            .map_err(|source| on_disk(&places.lock, source))?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => Err(FetchError::Busy {
                name: job.name.to_owned(),
                version: job.version.to_owned(),
            }),
            Err(TryLockError::Error(source)) => Err(on_disk(&places.lock, source)),
        }
    }
}

impl Drop for VersionClaim {
    /// Closing is not enough: a process that another thread forks at this moment holds a copy of
    /// the descriptor until its `exec`.
    fn drop(&mut self) {
        if let Err(_held_until_close) = self.0.unlock() {}
    }
}

/// Writes everything below the folder to the disk. That can take many seconds on a slow drive, so
/// it runs beside the call, and a cancelled call does not wait for its end.
fn flush(folder: &Path, reporter: &Reporter<'_>) -> Result<(), FetchError> {
    // Else a call cancelled before this one clears the folder while the thread goes through it.
    reporter.check_cancel()?;
    let path = folder.to_owned();
    let flushing = std::thread::spawn(move || system::flush(&path));
    while !flushing.is_finished() {
        reporter.check_cancel()?;
        std::thread::sleep(Duration::from_millis(10));
    }
    match flushing.join() {
        Ok(result) => result.map_err(|source| on_disk(folder, source)),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// Hands progress to the caller, not more often than it can be drawn, and notices a cancel.
struct Reporter<'a> {
    cancel: &'a Cancel,
    progress: &'a mut dyn FnMut(Progress),
    every: Duration,
    current: Progress,
    reported: Instant,
}

impl<'a> Reporter<'a> {
    fn new(cancel: &'a Cancel, progress: &'a mut dyn FnMut(Progress), every: Duration) -> Self {
        Self {
            cancel,
            progress,
            every,
            current: Progress {
                step: Step::Checking,
                done: 0,
                total: 0,
            },
            reported: Instant::now(),
        }
    }

    fn check_cancel(&self) -> Result<(), FetchError> {
        if self.cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        Ok(())
    }

    fn begin(&mut self, step: Step, done: u64, total: u64) -> Result<(), FetchError> {
        self.current = Progress { step, done, total };
        self.report()
    }

    fn advance(&mut self, done: u64) -> Result<(), FetchError> {
        self.current.done = done.min(self.current.total);
        if self.reported.elapsed() < self.every {
            return self.check_cancel();
        }
        self.report()
    }

    fn finish(&mut self) -> Result<(), FetchError> {
        self.current.done = self.current.total;
        self.report()
    }

    fn report(&mut self) -> Result<(), FetchError> {
        self.check_cancel()?;
        (self.progress)(self.current);
        self.reported = Instant::now();
        Ok(())
    }
}

#[expect(
    clippy::create_dir,
    reason = "a missing parent is a data folder that is gone, and must stay missing"
)]
fn make_folder(path: &Path) -> Result<(), FetchError> {
    match fs::create_dir(path) {
        Err(source) if source.kind() != ErrorKind::AlreadyExists => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Whether anything has this name, a link to nothing included.
fn exists(path: &Path) -> Result<bool, FetchError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(source) => Err(on_disk(path, source)),
    }
}

fn remove_folder(path: &Path) -> Result<(), FetchError> {
    match remove_tree_raw(path) {
        Err(source) if source.kind() != ErrorKind::NotFound => Err(on_disk(path, source)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Does `step` on `path`, again on Windows while another program keeps it open.
pub(super) fn retry_in_use<T>(path: &Path, step: impl Fn() -> io::Result<T>) -> io::Result<T> {
    #[cfg(windows)]
    {
        crate::engine::saves::while_in_use(path, step)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        step()
    }
}

fn remove_tree_raw(path: &Path) -> io::Result<()> {
    retry_in_use(path, || fs::remove_dir_all(path))
}

fn remove_file_raw(path: &Path) -> io::Result<()> {
    retry_in_use(path, || fs::remove_file(path))
}

fn rename_raw(from: &Path, to: &Path) -> io::Result<()> {
    retry_in_use(from, || fs::rename(from, to))
}

fn on_disk(path: &Path, source: io::Error) -> FetchError {
    #[cfg(windows)]
    if crate::engine::saves::is_in_use(path, &source) {
        return FetchError::InUse {
            path: path.to_owned(),
        };
    }
    let path = path.to_owned();
    match source.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => FetchError::DiskFull { path },
        _ => FetchError::File { path, source },
    }
}

/// Why a package is not there. With several addresses it is the reason of the last one.
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("cancelled")]
    Cancelled,
    #[error("another launcher is working on {name} {version}")]
    Busy { name: String, version: String },
    #[error("no connection to {address}: {detail}")]
    NoConnection { address: String, detail: String },
    #[error("the connection to {address} was cut after {received} of {size} bytes: {detail}")]
    Cut {
        address: String,
        received: u64,
        size: u64,
        detail: String,
    },
    #[error("{address} answered with HTTP status {status}")]
    Status { address: String, status: u16 },
    #[error("{address} is not an HTTPS address to a public host")]
    NotHttps { address: String },
    #[error("{address} sends {}, expected {expected} bytes", found.map_or_else(|| "another size".to_owned(), |found| format!("{found} bytes")))]
    WrongSize {
        address: String,
        expected: u64,
        /// The size the server named, when it named one.
        found: Option<u64>,
    },
    #[error("the file from {address} has the SHA-256 {found}, expected {expected}")]
    WrongSha256 {
        address: String,
        expected: Sha256,
        found: Sha256,
    },
    #[error("{missing} bytes of space are missing in {}", path.display())]
    NoSpace { path: PathBuf, missing: u64 },
    #[error("the disk is full at {}", path.display())]
    DiskFull { path: PathBuf },
    /// Another program keeps a file open past the wait.
    #[error("a file is in use: {}", path.display())]
    InUse { path: PathBuf },
    #[error("cannot unpack {name} {version}: {reason}")]
    Archive {
        name: String,
        version: String,
        reason: ArchiveError,
    },
    #[error("cannot use {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    #[error("{name:?} cannot be a file name")]
    BadName { name: String },
    #[error("{name} has no address")]
    NoAddress { name: String },
}

/// What is wrong with an archive whose size and SHA-256 were right.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("{detail}")]
    Unreadable { detail: String },
    #[error("it holds nothing")]
    Empty,
    #[error("the entry {} leads outside the folder", entry.display())]
    Outside { entry: PathBuf },
    #[error("the entry {} has the name of another one, or lies below a file or a link", entry.display())]
    Clash { entry: PathBuf },
    #[error("the entry {} is neither a file nor a folder nor a link", entry.display())]
    Special { entry: PathBuf },
    #[error("it has no member {member:?}")]
    NoMember { member: String },
    #[error("the member {member:?} has another size or SHA-256 than expected")]
    WrongMember { member: String },
}

#[cfg(test)]
#[path = "../../tests/unit/fetch/mod.rs"]
mod tests;
