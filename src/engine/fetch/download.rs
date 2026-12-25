//! Loads a package's file piece by piece and proves its size and SHA-256; a build without a
//! SHA-256 to prove gets its size proven, and is put together from pieces only where the server
//! promised that they belong to one file.
//!
//! The network runs on a small runtime of this call alone and only while the call waits for it:
//! what arrives is written before the next piece is asked for, so a slow disk slows the server
//! down and the memory stays small.

use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io::{ErrorKind, Write};
use std::time::Duration;

use reqwest::header::{
    ACCEPT_ENCODING, CONTENT_RANGE, ETAG, HeaderMap, HeaderName, IF_RANGE, LAST_MODIFIED, LOCATION,
    RANGE, TRANSFER_ENCODING,
};
use reqwest::{Client, Response, StatusCode, Url, redirect};
use serde::{Deserialize, Serialize};
use tokio::runtime::{self, Runtime};

use super::record::{Sha256, sha256_of};
use super::{
    Conduct, FetchError, Job, Places, PublicResolver, Reporter, Step, on_disk, refuses_host, system,
};
use crate::engine::list::is_local_host;

const MOST_REDIRECTS: usize = 10;
/// A try that brought this much makes the tries count from the start again, so a line that drops
/// every few minutes still loads a large file.
const WORTHWHILE: u64 = 64 * 1024;

/// Leaves the job's file whole and proven in the work folder, and gives its SHA-256.
pub(super) fn download(
    conduct: &Conduct,
    job: &Job<'_>,
    places: &Places,
    reporter: &mut Reporter<'_>,
) -> Result<Sha256, FetchError> {
    let part = Part::open(job, places)?;
    check_space(job, places, &part)?;
    let mut loading = Loading {
        conduct,
        job,
        reporter,
        network: Network::new(conduct, job.own_source).map_err(|detail| {
            FetchError::NoConnection {
                address: job.addresses.join(", "),
                detail,
            }
        })?,
        part,
    };
    let mut last = None;
    for address in job.addresses {
        match loading.load_from(address) {
            Ok(sha256) => return Ok(sha256),
            Err(error) if error.is_about_the_address() => last = Some(error),
            Err(error) => return Err(error),
        }
    }
    Err(last.unwrap_or_else(|| FetchError::NoAddress {
        name: job.name.to_owned(),
    }))
}

#[cfg(all(test, target_os = "linux"))]
thread_local! {
    pub(super) static SPACE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn check_space(job: &Job<'_>, places: &Places, part: &Part<'_>) -> Result<(), FetchError> {
    let free = system::free_space(&places.work).map_err(|source| on_disk(&places.work, source))?;
    #[cfg(all(test, target_os = "linux"))]
    let free = SPACE.get().unwrap_or(free);
    let needed = job
        .size
        .saturating_sub(part.length)
        .saturating_add(job.unpacked_size);
    if needed > free {
        return Err(FetchError::NoSpace {
            path: places.work.clone(),
            missing: needed - free,
        });
    }
    Ok(())
}

impl FetchError {
    /// Whether another address of the same file can still bring it.
    fn is_about_the_address(&self) -> bool {
        match self {
            Self::NoConnection { .. }
            | Self::Cut { .. }
            | Self::Status { .. }
            | Self::NotHttps { .. }
            | Self::WrongSize { .. }
            | Self::WrongSha256 { .. } => true,
            Self::Cancelled
            | Self::Busy { .. }
            | Self::NoSpace { .. }
            | Self::DiskFull { .. }
            | Self::Archive { .. }
            | Self::File { .. }
            | Self::InUse { .. }
            | Self::BadName { .. }
            | Self::NoAddress { .. } => false,
        }
    }
}

struct Loading<'a, 'r> {
    conduct: &'a Conduct,
    job: &'a Job<'a>,
    reporter: &'a mut Reporter<'r>,
    network: Network,
    part: Part<'a>,
}

impl Loading<'_, '_> {
    /// Loads the file from one address, proves it and gives its SHA-256. A wrong SHA-256 is final
    /// for the address, unless the file was put together from pieces that may not belong
    /// together: then it is loaded once more from the start.
    fn load_from(&mut self, address: &str) -> Result<Sha256, FetchError> {
        let mut started_over = false;
        loop {
            self.load_with_tries(address)?;
            let found = self.part.sha256(self.reporter)?;
            let Some(expected) = self.job.sha256 else {
                return Ok(found);
            };
            if found == expected {
                return Ok(found);
            }
            let pieced = self.part.pieced;
            self.part.clear()?;
            if started_over || !pieced {
                return Err(FetchError::WrongSha256 {
                    address: address.to_owned(),
                    expected,
                    found,
                });
            }
            started_over = true;
        }
    }

    fn load_with_tries(&mut self, address: &str) -> Result<(), FetchError> {
        let mut furthest = self.part.length;
        let mut pauses = self.conduct.pauses.iter();
        loop {
            let error = match self.load_rest(address) {
                Err(error @ (FetchError::NoConnection { .. } | FetchError::Cut { .. })) => error,
                done_or_final => return done_or_final,
            };
            if self.part.length >= furthest.saturating_add(WORTHWHILE) {
                furthest = self.part.length;
                pauses = self.conduct.pauses.iter();
            }
            let Some(pause) = pauses.next() else {
                return Err(error);
            };
            self.reporter
                .begin(Step::Waiting, self.part.length, self.job.size)?;
            self.network
                .wait(self.reporter, *pause, std::future::pending::<()>())?;
        }
    }

    /// One try: asks for what is missing, and for everything when that cannot be had alone.
    fn load_rest(&mut self, address: &str) -> Result<(), FetchError> {
        let size = self.job.size;
        loop {
            self.reporter
                .begin(Step::Downloading, self.part.length, size)?;
            if self.part.length == size {
                return Ok(());
            }
            let from = self.part.length;
            let version = self.part.version_at(address);
            let response = self.request(address, from, version)?;
            let found = FileVersion::of(response.headers());
            match response.status() {
                StatusCode::PARTIAL_CONTENT if from > 0 => {
                    let same_file = match (version, &found) {
                        (Some(version), Some(found)) => Some(version == found),
                        _ => None,
                    };
                    // Without a SHA-256 that proves the whole afterwards, only the server's
                    // promise of the same file lets the pieces be joined.
                    let unprovable = same_file.is_none() && self.job.sha256.is_none();
                    if same_file == Some(false) || unprovable || !continues(&response, from, size) {
                        self.part.clear()?;
                        continue;
                    }
                    self.part.pieced |= same_file.is_none();
                    self.part.note_source(address, found)?;
                }
                StatusCode::RANGE_NOT_SATISFIABLE if from > 0 => {
                    self.part.clear()?;
                    continue;
                }
                StatusCode::OK => {
                    if let Some(found) = response.content_length()
                        && found != size
                    {
                        return Err(self.wrong_size(address, Some(found)));
                    }
                    self.part.clear()?;
                    self.part.note_source(address, found)?;
                    self.reporter.begin(Step::Downloading, 0, size)?;
                }
                status => {
                    return Err(FetchError::Status {
                        address: address.to_owned(),
                        status: status.as_u16(),
                    });
                }
            }
            return self.receive(address, response);
        }
    }

    /// Follows redirects, each only to an address that a request may go to.
    fn request(
        &self,
        address: &str,
        from: u64,
        version: Option<&FileVersion>,
    ) -> Result<Response, FetchError> {
        let mut url = Url::parse(address).map_err(|_malformed| FetchError::NotHttps {
            address: address.to_owned(),
        })?;
        for _ in 0..=MOST_REDIRECTS {
            let allowed = self.network.wait(
                self.reporter,
                self.conduct.silence,
                self.conduct
                    .allows(&url, self.job.own_source, self.network.behind_proxy),
            )?;
            // Only a name's lookup can run out of time, and that name is one this computer
            // cannot resolve.
            if allowed == Some(false) {
                return Err(FetchError::NotHttps {
                    address: url.to_string(),
                });
            }
            let mut request = self.network.client.get(url.clone());
            if from > 0 {
                request = request.header(RANGE, format!("bytes={from}-"));
                if let Some(version) = version {
                    request = request.header(IF_RANGE, &version.value);
                }
            }
            let response =
                match self
                    .network
                    .wait(self.reporter, self.conduct.silence, request.send())?
                {
                    Some(Ok(response)) => response,
                    Some(Err(error)) if error.is_connect() => {
                        return Err(FetchError::NoConnection {
                            address: address.to_owned(),
                            detail: detail_of(error),
                        });
                    }
                    Some(Err(error)) => return Err(self.cut(address, detail_of(error))),
                    None => return Err(self.silent(address)),
                };
            if !response.status().is_redirection() {
                return Ok(response);
            }
            let target = response
                .headers()
                .get(LOCATION)
                .and_then(|target| target.to_str().ok())
                .and_then(|target| url.join(target).ok());
            let Some(target) = target else {
                return Ok(response);
            };
            url = target;
        }
        Err(FetchError::NoConnection {
            address: address.to_owned(),
            detail: format!("more than {MOST_REDIRECTS} redirects"),
        })
    }

    fn receive(&mut self, address: &str, mut response: Response) -> Result<(), FetchError> {
        // A body that says where it ends and ends early is a smaller file. Without that, an early
        // end looks the same as a cut line. Part of a file proves neither.
        let end_is_told = response.status() == StatusCode::OK
            && response.headers().contains_key(TRANSFER_ENCODING);
        let size = self.job.size;
        loop {
            let silence = self.conduct.silence;
            match self
                .network
                .wait(self.reporter, silence, response.chunk())?
            {
                Some(Ok(Some(piece))) => {
                    let room = usize::try_from(size - self.part.length).unwrap_or(usize::MAX);
                    if piece.len() > room {
                        self.part.clear()?;
                        return Err(self.wrong_size(address, None));
                    }
                    self.part.append(&piece)?;
                    self.reporter.advance(self.part.length)?;
                }
                // Once every byte is there, how the connection ends says nothing about the file.
                _ if self.part.length == size => return self.reporter.finish(),
                Some(Ok(None)) if end_is_told => {
                    let found = self.part.length;
                    self.part.clear()?;
                    return Err(self.wrong_size(address, Some(found)));
                }
                Some(Ok(None)) => {
                    return Err(self.cut(address, "the server closed it".to_owned()));
                }
                Some(Err(error)) => return Err(self.cut(address, detail_of(error))),
                None => return Err(self.silent(address)),
            }
        }
    }

    fn cut(&self, address: &str, detail: String) -> FetchError {
        FetchError::Cut {
            address: address.to_owned(),
            received: self.part.length,
            size: self.job.size,
            detail,
        }
    }

    fn silent(&self, address: &str) -> FetchError {
        let seconds = self.conduct.silence.as_secs();
        self.cut(address, format!("the server sent nothing for {seconds} s"))
    }

    fn wrong_size(&self, address: &str, found: Option<u64>) -> FetchError {
        FetchError::WrongSize {
            address: address.to_owned(),
            expected: self.job.size,
            found,
        }
    }
}

impl Conduct {
    /// Whether a request may go to `url`. The test door's stand-in server is always allowed.
    /// For the larp of a person's repository (`own_source`), `https` only, a local host is
    /// refused before the request and, behind a proxy (`behind_proxy`), a host that this computer
    /// looks up to any local address too. Any other download needs `https` and gets no address
    /// check of ours.
    async fn allows(&self, url: &Url, own_source: bool, behind_proxy: bool) -> bool {
        #[cfg(test)]
        if let Some(door) = self.door
            && url.scheme() == "http"
            && url.socket_addrs(|| None).is_ok_and(|found| found == [door])
        {
            return true;
        }
        if url.scheme() != "https" {
            return false;
        }
        if !own_source {
            return true;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        !if behind_proxy {
            refuses_host(host).await
        } else {
            is_local_host(host)
        }
    }
}

/// Whether a partial answer goes on exactly where the file on the disk stops, in a file of the
/// expected size.
fn continues(response: &Response, from: u64, size: u64) -> bool {
    let Some((start, total)) = response
        .headers()
        .get(CONTENT_RANGE)
        .and_then(|range| range.to_str().ok())
        .and_then(|range| range.strip_prefix("bytes "))
        .and_then(|range| range.split_once('/'))
        .and_then(|(span, total)| Some((span.split_once('-')?.0, total)))
    else {
        return false;
    };
    start.parse() == Ok(from) && (total == "*" || total.parse() == Ok(size))
}

/// The error with its causes in one line. The address is left out: after a redirect it can carry a
/// signature.
fn detail_of(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut detail = error.to_string();
    let mut cause = error.source();
    while let Some(inner) = cause {
        detail.push_str(": ");
        detail.push_str(&inner.to_string());
        cause = inner.source();
    }
    detail
}

struct Network {
    client: Client,
    /// Empty only while the value is dropped.
    runtime: Option<Runtime>,
    /// Whether requests may go through a proxy: the link's host is then judged before each one.
    behind_proxy: bool,
}

impl Network {
    fn new(conduct: &Conduct, own_source: bool) -> Result<Self, String> {
        let runtime = runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        // A packed answer would have another size than the file.
        let headers = HeaderMap::from_iter([(
            ACCEPT_ENCODING,
            reqwest::header::HeaderValue::from_static("identity"),
        )]);
        let mut builder = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(conduct.connect)
            .default_headers(headers);
        #[cfg(test)]
        if let Some(proxy) = &conduct.proxy {
            builder = proxy.configure(builder);
        }
        #[cfg(test)]
        let proxy = conduct.proxy.clone();
        #[cfg(not(test))]
        let proxy = super::Proxy::from_environment();
        let proxy = proxy.filter(|_| own_source);
        if own_source {
            builder = builder.dns_resolver(PublicResolver::behind(proxy.as_ref()));
        }
        let client = builder.build().map_err(detail_of)?;
        Ok(Self {
            client,
            runtime: Some(runtime),
            behind_proxy: proxy.is_some(),
        })
    }

    /// Waits for the network, for at most `limit`; nothing comes back when that time ran out. A
    /// cancel ends the wait at once.
    fn wait<T>(
        &self,
        reporter: &Reporter<'_>,
        limit: Duration,
        work: impl Future<Output = T>,
    ) -> Result<Option<T>, FetchError> {
        let runtime = self
            .runtime
            .as_ref()
            .expect("the runtime lives as long as the network");
        runtime.block_on(async {
            tokio::select! {
                biased;
                () = reporter.cancel.cancelled() => Err(FetchError::Cancelled),
                done = tokio::time::timeout(limit, work) => Ok(done.ok()),
            }
        })
    }
}

impl Drop for Network {
    /// A name lookup cannot be ended, and dropping the runtime would wait for it.
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// What a server says about which version of the file it sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileVersion {
    etag: bool,
    value: String,
}

impl FileVersion {
    /// The strong entity tag or else the date. A weak tag does not promise the same bytes.
    fn of(headers: &HeaderMap) -> Option<Self> {
        let text = |name: HeaderName| {
            let value = headers.get(name)?.to_str().ok()?;
            Some(value.to_owned())
        };
        if let Some(value) = text(ETAG).filter(|tag| tag.starts_with('"')) {
            return Some(Self { etag: true, value });
        }
        let value = text(LAST_MODIFIED)?;
        Some(Self { etag: false, value })
    }
}

/// Where the bytes on the disk came from, and which file they are to become.
#[derive(Debug, Serialize, Deserialize)]
struct Source {
    /// Nothing for a build without a SHA-256 to prove.
    sha256: Option<Sha256>,
    size: u64,
    address: String,
    version: Option<FileVersion>,
}

impl Source {
    /// The source an earlier call wrote down beside the download, when it can be read.
    fn read(places: &Places) -> Option<Self> {
        fs::read(&places.source)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Source>(&bytes).ok())
    }

    /// Whether the bytes of this source are the file `job` fetches, at `length` bytes on the
    /// disk, so that the fetch goes on from them. Without a SHA-256 to prove the whole file, only
    /// where the server can be asked to promise the rest is of the same one.
    fn fits(&self, job: &Job<'_>, length: u64) -> bool {
        self.sha256 == job.sha256
            && self.size == job.size
            && length <= job.size
            && (job.sha256.is_some()
                || (length < job.size
                    && self.version.is_some()
                    && job.addresses.contains(&self.address)))
    }
}

/// The file as far as it was loaded.
struct Part<'a> {
    job: &'a Job<'a>,
    places: &'a Places,
    file: File,
    length: u64,
    source: Option<Source>,
    /// Whether it was put together from pieces that nobody promised to be of one file.
    pieced: bool,
}

/// The bytes of an earlier call's download that [`Part::open`] would go on from, without making or
/// clearing any file.
pub(super) fn kept(job: &Job<'_>, places: &Places) -> u64 {
    let Ok(metadata) = fs::metadata(&places.download) else {
        return 0;
    };
    if !metadata.is_file() {
        return 0;
    }
    let length = metadata.len();
    Source::read(places)
        .filter(|source| source.fits(job, length))
        .map_or(0, |_| length)
}

impl<'a> Part<'a> {
    /// Takes up what an earlier call left, if it was to become the same file: without a SHA-256
    /// to prove it, only where the server can be asked to promise the rest is of that file.
    fn open(job: &'a Job<'a>, places: &'a Places) -> Result<Self, FetchError> {
        let path = &places.download;
        let failed = |source| on_disk(path, source);
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .map_err(failed)?;
        let length = file.metadata().map_err(failed)?.len();
        let source = Source::read(places).filter(|source| source.fits(job, length));
        let fits = source.is_some();
        let mut part = Self {
            job,
            places,
            file,
            length,
            source,
            pieced: length > 0,
        };
        if !fits {
            part.clear()?;
        }
        Ok(part)
    }

    /// Starts over in a file of its own: the one there can be a second name of a version's file,
    /// left by a kill after the switch, and must stay whole.
    fn clear(&mut self) -> Result<(), FetchError> {
        let path = &self.places.download;
        let failed = |source| on_disk(path, source);
        match fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(failed(error)),
            Ok(()) | Err(_) => {}
        }
        self.file = OpenOptions::new()
            .append(true)
            .create_new(true)
            .open(path)
            .map_err(failed)?;
        self.length = 0;
        self.source = None;
        self.pieced = false;
        Ok(())
    }

    fn append(&mut self, piece: &[u8]) -> Result<(), FetchError> {
        let written = self.file.write_all(piece);
        self.length = match &written {
            Ok(()) => self.length.saturating_add(piece.len() as u64),
            // A full disk can take a first part of the piece.
            Err(_) => self.file.metadata().map_or(0, |metadata| metadata.len()),
        };
        written.map_err(|source| on_disk(&self.places.download, source))
    }

    /// Which version the bytes are of, when they came from this address.
    fn version_at(&self, address: &str) -> Option<&FileVersion> {
        let source = self.source.as_ref()?;
        if source.address != address {
            return None;
        }
        source.version.as_ref()
    }

    /// Writes down where the next bytes come from, before the first of them is written.
    fn note_source(
        &mut self,
        address: &str,
        version: Option<FileVersion>,
    ) -> Result<(), FetchError> {
        let source = Source {
            sha256: self.job.sha256,
            size: self.job.size,
            address: address.to_owned(),
            version,
        };
        let path = &self.places.source;
        let beside = path.with_extension("new");
        serde_json::to_vec(&source)
            .map_err(std::io::Error::from)
            .and_then(|bytes| fs::write(&beside, bytes))
            .and_then(|()| fs::rename(&beside, path))
            .map_err(|source| on_disk(path, source))?;
        self.source = Some(source);
        Ok(())
    }

    fn sha256(&self, reporter: &mut Reporter<'_>) -> Result<Sha256, FetchError> {
        let path = &self.places.download;
        reporter.begin(Step::Checking, 0, self.length)?;
        let found = sha256_of(path, &mut 0, reporter)?.ok_or_else(|| {
            on_disk(
                path,
                std::io::Error::other("the download cannot be read back"),
            )
        })?;
        reporter.finish()?;
        Ok(found)
    }
}
