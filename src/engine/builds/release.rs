//! Asks a build's repository for its newest release, as GitHub's and Forgejo's release lists
//! answer. Select the release before looking for its package: never downgrade on a bad match.

use std::collections::HashSet;
use std::error::Error;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use reqwest::{Client, StatusCode, redirect};
use serde::Deserialize;
use tokio::runtime::{self, Runtime};

use super::own::{self, FileRule, OwnLookup};
use super::{Found, LookupError, Mark, Release, Source};
use crate::engine::fetch::{
    Archive, Asset, Cancel, Download, MAX_TEXT, PRIVATE_NETWORK, Proxy, PublicResolver, Split,
    Sums, is_plain_name, refuses_host,
};
use crate::engine::list::{self, Build, CardMaker, Date, System};

/// The host whose repositories keep their releases at an API host of their own; every other host
/// is taken for a Forgejo or Gitea that keeps them below `/api/v1`.
const GITHUB: &str = "github.com";
const GITHUB_API: &str = "https://api.github.com/repos";
const FORGE_API: &str = "api/v1/repos";
/// A page of releases with their notes stays far below this.
pub(super) const MAX_ANSWER: usize = 8 << 20;
/// The releases GitHub and Forgejo put on one page. The larp's list asks for this size; every
/// other list keeps the host's default, which is the same.
const PAGE_SIZE: usize = 30;
/// The most pages one look-up reads: a stable release behind many newer test releases is found,
/// and a repository that never stops publishing them cannot hold a look-up open forever.
const MAX_PAGES: u32 = 10;
/// The largest file a list may name.
pub(super) const MAX_SIZE: u64 = 10_000_000_000;
/// The most parts an archive may come in whose entry does not say how many.
const MAX_UNCOUNTED: u16 = 99;
/// The file of a release that lists the SHA-256 of its other files.
const SUMS: &str = "SHA256SUMS.txt";
/// The parts of an archive's name that say it is for a system no build runs on here, or that it
/// holds the source: every build is a Windows program, started by Proton on Linux.
const OTHER_SYSTEMS: [&str; 5] = ["linux", "macos", "mac", "osx", "darwin"];
const SOURCE: [&str; 3] = ["src", "source", "sources"];
const ENDINGS: [(&str, Archive); 6] = [
    (".zip", Archive::Zip),
    (".tar", Archive::Tar),
    (".tar.gz", Archive::TarGz),
    (".tgz", Archive::TarGz),
    (".tar.xz", Archive::TarXz),
    (".tar.zst", Archive::TarZst),
];

/// How patient a lookup is. Only a test build has the door to a server without HTTPS.
#[derive(Debug, Clone)]
pub(crate) struct Pace {
    pub(crate) connect: Duration,
    /// How long the answer may take from the request to its last byte.
    pub(crate) answer: Duration,
    #[cfg(test)]
    pub(crate) door: Option<std::net::SocketAddr>,
    /// A proxy a test gives the client by hand; the released program reads the environment.
    #[cfg(test)]
    pub(crate) proxy: Option<Proxy>,
}

impl Pace {
    pub(crate) const RELEASED: Self = Self {
        connect: Duration::from_secs(15),
        answer: Duration::from_secs(30),
        #[cfg(test)]
        door: None,
        #[cfg(test)]
        proxy: None,
    };

    /// The address a request goes to: in a test build with a door, the test's server, with the
    /// host the released program would ask as the first part of the path.
    fn address(&self, address: String) -> String {
        #[cfg(test)]
        if let Some(door) = self.door
            && let Some(rest) = address.strip_prefix("https://")
        {
            return format!("http://{door}/{rest}");
        }
        address
    }

    /// Whether `address` is the test's own server. Only a test build has a door.
    #[cfg(test)]
    fn is_door(&self, address: &str) -> bool {
        self.door
            .is_some_and(|door| address.starts_with(&format!("http://{door}/")))
    }

    #[cfg(not(test))]
    fn is_door(&self, _address: &str) -> bool {
        false
    }
}

/// The proxy a lookup of the larp from a person's repository may go through: by hand in a test,
/// else as the environment names one.
fn proxy_of(pace: &Pace) -> Option<Proxy> {
    #[cfg(test)]
    {
        pace.proxy.clone()
    }
    #[cfg(not(test))]
    {
        let _ = pace;
        Proxy::from_environment()
    }
}

/// The newest release of a build of the signed list that its maker does not call a test release.
pub(crate) fn newest(pace: &Pace, build: &Build, cancel: &Cancel) -> Result<Found, LookupError> {
    let (release, published, fraction, address) = newest_release(pace, build, false, cancel)?;
    let Package {
        asset,
        size,
        archive,
        download,
        sums,
    } = package(&release, build).map_err(|unfit| {
        unfit_error(build, &build.repository, &release.tag_name, unfit, &address)
    })?;
    if !(1..=MAX_SIZE).contains(&size) {
        return Err(LookupError::Unreadable {
            address,
            detail: format!("the archive {asset:?} has {size} bytes"),
            refused: true,
        });
    }
    Ok(Found {
        release: Release {
            published,
            fraction,
            asset,
            size,
            source: Source::of(build).key(),
            download,
            sums,
            archive,
            version: release.tag_name,
        },
    })
}

/// The newest release of an own build's repository that its maker does not call a test release,
/// with its archive chosen under `rule` for `system` and a card of `maker`, or the rows for the
/// person to pick from.
pub(crate) fn newest_own(
    pace: &Pace,
    build: &Build,
    rule: Option<&FileRule>,
    system: System,
    maker: Option<CardMaker>,
    cancel: &Cancel,
) -> Result<OwnLookup, LookupError> {
    let (release, published, fraction, address) = newest_release(pace, build, true, cancel)?;
    own::package(&release, build, rule, system, maker, published, &fraction)
        .map_err(|unfit| unfit_error(build, &build.repository, &release.tag_name, unfit, &address))
}

/// The newest release of `build`'s repository that its maker does not call a test release, its
/// publication time and the address of the page it was read from. `linked`: the own build of a
/// person's repository, whose hosts and redirects are checked.
fn newest_release(
    pace: &Pace,
    build: &Build,
    linked: bool,
    cancel: &Cancel,
) -> Result<(RawRelease, u64, String, String), LookupError> {
    let repository = &build.repository;
    let releases = releases_of(repository, linked).ok_or_else(|| LookupError::Repository {
        detail: format!(
            "{repository} is not a public repository address like https://host/owner/name"
        ),
        repository: repository.clone(),
    })?;
    let address = pace.address(releases);
    let proxy = if linked { proxy_of(pace) } else { None };
    let network =
        Network::new(pace, linked, proxy.as_ref()).map_err(|detail| LookupError::NoConnection {
            address: address.clone(),
            detail,
        })?;
    // A name whose lookup runs out of time is one this computer cannot resolve.
    if proxy.is_some()
        && !pace.is_door(&address)
        && let Ok(url) = reqwest::Url::parse(&address)
        && let Some(host) = url.host_str()
        && network.wait(cancel, refuses_host(host))? == Some(true)
    {
        return Err(LookupError::PrivateNetwork {
            address: address.clone(),
        });
    }
    let mut newest: Option<((u64, String), RawRelease, String)> = None;
    let mut tied = false;
    let mut seen = HashSet::new();
    let mut page = 1;
    loop {
        let page_url = page_address(&address, page);
        let body = network.get(&page_url, cancel)?;
        let releases: Vec<RawRelease> =
            serde_json::from_slice(&body).map_err(|error| LookupError::Unreadable {
                address: page_url.clone(),
                detail: error.to_string(),
                refused: false,
            })?;
        let count = releases.len();
        let unreadable = |detail: String| LookupError::Unreadable {
            address: page_url.clone(),
            detail,
            refused: true,
        };
        let mut fresh = 0;
        for release in releases {
            if !seen.insert(release.tag_name.clone()) {
                continue;
            }
            fresh += 1;
            if release.draft || release.prerelease || !is_of_series(build, &release.tag_name) {
                continue;
            }
            let published = release
                .published_at
                .as_deref()
                .and_then(publication)
                .ok_or_else(|| {
                    unreadable(format!("the release {:?} has no date", release.tag_name))
                })?;
            match newest.as_ref() {
                Some((known, _, _)) if published < *known => {}
                Some((known, _, _)) if published == *known => tied = true,
                _ => {
                    newest = Some((published, release, page_url.clone()));
                    tied = false;
                }
            }
        }
        // A host that ignores `page` answers the same page again: stop rather than read it
        // until the bound.
        if count < PAGE_SIZE || fresh == 0 || page == MAX_PAGES {
            break;
        }
        page += 1;
    }
    let Some(((published, fraction), release, address)) = newest else {
        return Err(LookupError::NoRelease {
            repository: repository.clone(),
        });
    };
    if tied {
        return Err(LookupError::Unreadable {
            address,
            detail: "multiple releases share the latest publication time".into(),
            refused: true,
        });
    }
    if !is_plain_name(&release.tag_name) {
        return Err(LookupError::BadVersion {
            repository: repository.clone(),
            version: release.tag_name,
        });
    }
    Ok((release, published, fraction, address))
}

/// Whether a release with this tag is one of `build`'s: it begins and ends as the list says, and
/// not as another build of the repository does.
fn is_of_series(build: &Build, tag: &str) -> bool {
    let begins = build.tag_prefix.as_deref().unwrap_or_default();
    let ends = build.tag_suffix.as_deref().unwrap_or_default();
    let mut others = build.other_suffixes.iter();
    tag.starts_with(begins) && tag.ends_with(ends) && !others.any(|other| tag.ends_with(other))
}

/// Why a release gave no archive package, as a lookup error. `address` is the release page it was
/// read from.
fn unfit_error(
    build: &Build,
    repository: &str,
    version: &str,
    unfit: Unfit,
    address: &str,
) -> LookupError {
    let unreadable = |detail: String| LookupError::Unreadable {
        address: address.to_owned(),
        detail,
        refused: true,
    };
    match unfit {
        Unfit::NoArchive => LookupError::NoArchive {
            build: display_name(build),
            repository: repository.to_owned(),
            version: version.to_owned(),
        },
        Unfit::SeveralArchives(names) => LookupError::SeveralArchives {
            build: display_name(build),
            repository: repository.to_owned(),
            version: version.to_owned(),
            names,
        },
        Unfit::Sums => unreadable(format!(
            "the release {version:?} has no single {SUMS} of 1 to {MAX_TEXT} bytes"
        )),
        Unfit::Address(name) => unreadable(format!(
            "the release {version:?} names {name:?} at an address the launcher does not take"
        )),
        Unfit::BadSize(name, size) => unreadable(format!("the archive {name:?} has {size} bytes")),
    }
}

/// The name a lookup error calls `build` by: an own build's one-line form, a listed build's name.
fn display_name(build: &Build) -> String {
    if own::is_own_id(&build.id) {
        own::label_of(&build.repository)
    } else {
        build.name.clone()
    }
}

/// The address of the repository's release list's `page`; `first` is the address of its first page.
fn page_address(first: &str, page: u32) -> String {
    if page == 1 {
        return first.to_owned();
    }
    if first.contains('?') {
        format!("{first}&page={page}")
    } else {
        format!("{first}?page={page}")
    }
}

/// The address of the repository's release list: `https://<host>/<owner>/<name>` as the list
/// names it. An own build asks for a full page of releases.
fn releases_of(repository: &str, linked: bool) -> Option<String> {
    let (host, path) = repository.strip_prefix("https://")?.split_once('/')?;
    let (owner, name) = path.split_once('/')?;
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return None;
    }
    if linked && (list::is_local_host(host) || host.contains([':', '@'])) {
        return None;
    }
    let github = host.eq_ignore_ascii_case(GITHUB);
    let query = match (linked, github) {
        (false, _) => "",
        (true, true) => "?per_page=30",
        (true, false) => "?limit=30",
    };
    Some(if github {
        format!("{GITHUB_API}/{owner}/{name}/releases{query}")
    } else {
        format!("https://{host}/{FORGE_API}/{owner}/{name}/releases{query}")
    })
}

/// The release's chosen file, and the list its maker published to check it with.
pub(super) struct Package {
    pub(super) asset: String,
    pub(super) size: u64,
    pub(super) archive: Archive,
    pub(super) download: Download,
    pub(super) sums: Option<Sums>,
}

/// Why a release gives no package.
pub(super) enum Unfit {
    NoArchive,
    /// The names of the archives it could be.
    SeveralArchives(Vec<String>),
    /// It names a list of sums that cannot be read, or two.
    Sums,
    /// Its chosen archive is not at an address the launcher takes.
    Address(String),
    /// Its archive has no size within the bounds the launcher takes.
    BadSize(String, u64),
}

/// Whether larp's release names `name` as its full package for `system` and a card of `maker`.
pub(super) fn larp_asset(name: &str, system: System, maker: Option<CardMaker>) -> bool {
    match (system, maker) {
        (System::Linux, _) => name.starts_with("larp-") && name.ends_with("-linux-FULL.zip"),
        (System::Windows, Some(CardMaker::Nvidia)) => name.ends_with("-windows-FULL.zip"),
        (System::Windows, Some(CardMaker::Amd)) => name.ends_with("-amd-FULL.zip"),
        (System::Windows, Some(CardMaker::Intel)) => name.ends_with("-arc-FULL.zip"),
        (System::Windows, None | Some(CardMaker::Apple)) | (System::MacOs, _) => false,
    }
}

/// Whether `address` is the local stand-in server a test build's requests go through.
#[cfg(test)]
fn test_door_address(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("http://127.0.0.1:") else {
        return false;
    };
    let Some((port, path)) = rest.split_once('/') else {
        return false;
    };
    !path.is_empty()
        && port
            .parse::<u16>()
            .is_ok_and(|number| number != 0 && number.to_string() == port)
}

#[cfg(not(test))]
fn test_door_address(_address: &str) -> bool {
    false
}

/// The host of a plain `https://` address, before its first `/`.
fn address_host(address: &str) -> Option<&str> {
    address
        .strip_prefix("https://")?
        .split_once('/')
        .map(|(host, _path)| host)
}

/// Whether `address` is the HTTPS address of a file the launcher takes a download from: a test
/// build also takes the local stand-in server, the door its requests go through; any public host
/// is taken for the file itself, and a local or private host is not.
pub(super) fn takes_address(address: &str) -> bool {
    test_door_address(address)
        || (list::is_address(address)
            && address_host(address).is_some_and(|host| !list::is_local_host(host)))
}

fn package(release: &RawRelease, build: &Build) -> Result<Package, Unfit> {
    let tag = release.tag_name.as_str();
    let suffix = build.tag_suffix.as_deref().unwrap_or_default();
    let version = tag.strip_suffix(suffix).unwrap_or(tag);
    let version = version.strip_prefix('v').unwrap_or(version);
    let selected = build
        .archive_name
        .as_ref()
        .map(|name| name.replace("{tag}", tag).replace("{version}", version));
    let parts = build.archive_parts.or_else(|| {
        let name = selected.as_deref()?;
        part_count(&release.assets, name)
    });
    if let Some(count) = parts {
        let name = selected.ok_or(Unfit::NoArchive)?;
        let (_, archive) = archive_of(&name).ok_or(Unfit::NoArchive)?;
        let (size, split) = numbered(&release.assets, &name, count).ok_or(Unfit::NoArchive)?;
        // Parts are an archive only as one whole set, a list of their sums included.
        let sums = sums_for(&release.assets, &name).map_err(|_| Unfit::NoArchive)?;
        return Ok(Package {
            asset: name,
            size,
            archive,
            download: Download::Split(split),
            sums,
        });
    }
    let mut found = release.assets.iter().filter_map(|asset| {
        let (stem, archive) = archive_of(&asset.name)?;
        if let Some(name) = &selected {
            return (*name == asset.name).then_some((asset, archive));
        }
        let mut parts = stem
            .split(|character: char| !character.is_ascii_alphanumeric())
            .map(str::to_ascii_lowercase);
        let elsewhere = parts
            .any(|part| OTHER_SYSTEMS.contains(&part.as_str()) || SOURCE.contains(&part.as_str()));
        (!elsewhere).then_some((asset, archive))
    });
    match (found.next(), found.next()) {
        (Some((one, archive)), None) => Ok(Package {
            asset: one.name.clone(),
            size: one.size,
            archive,
            download: Download::Single(one.browser_download_url.clone()),
            sums: sums_for(&release.assets, &one.name)?,
        }),
        (None, _) => Err(Unfit::NoArchive),
        (Some(first), Some(second)) => Err(Unfit::SeveralArchives(
            [first, second]
                .into_iter()
                .chain(found)
                .map(|(asset, _)| asset.name.clone())
                .collect(),
        )),
    }
}

/// The release's list of sums to check `archive` against, where its maker published one.
pub(super) fn sums_for(assets: &[RawAsset], archive: &str) -> Result<Option<Sums>, Unfit> {
    let mut lists = assets.iter().filter(|asset| asset.name == SUMS);
    match (lists.next(), lists.next()) {
        (None, _) => Ok(None),
        (Some(list), None) if (1..=MAX_TEXT).contains(&list.size) => Ok(Some(Sums {
            list: list.file(),
            archive: archive.to_owned(),
        })),
        (Some(_), _) => Err(Unfit::Sums),
    }
}

pub(crate) fn is_archive(name: &str) -> bool {
    archive_of(name).is_some()
}

/// How many parts the release holds `name` in, for [`numbered`] to check; nothing where it holds
/// the archive whole, or more parts than a list without their count may bring.
fn part_count(assets: &[RawAsset], name: &str) -> Option<u16> {
    let is_whole = assets.iter().any(|asset| asset.name == name);
    let parts = assets
        .iter()
        .filter(|asset| own::numbered_base(&asset.name) == Some(name));
    let count = u16::try_from(parts.count()).ok()?;
    (!is_whole && (1..=MAX_UNCOUNTED).contains(&count)).then_some(count)
}

fn numbered(assets: &[RawAsset], name: &str, count: u16) -> Option<(u64, Split)> {
    let mut parts = vec![None; usize::from(count)];
    let mut size = 0_u64;
    for asset in assets {
        if asset.name == name {
            return None;
        }
        let Some(number) = asset
            .name
            .strip_prefix(name)
            .and_then(|s| s.strip_prefix('.'))
        else {
            continue;
        };
        if !number.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        if number.len() != 3 || asset.size == 0 {
            return None;
        }
        let index = number.parse::<usize>().ok()?.checked_sub(1)?;
        if parts.get_mut(index)?.replace(asset.file()).is_some() {
            return None;
        }
        size = size.checked_add(asset.size)?;
    }
    Some((
        size,
        Split {
            name: name.to_owned(),
            parts: parts.into_iter().collect::<Option<_>>()?,
        },
    ))
}

/// The name without its archive ending, and the kind of archive that ending names.
pub(super) fn archive_of(name: &str) -> Option<(&str, Archive)> {
    let &(ending, archive) = ENDINGS
        .iter()
        .filter(|(ending, _)| ends_with(name, ending))
        .max_by_key(|(ending, _)| ending.len())?;
    Some((name.get(..name.len() - ending.len())?, archive))
}

/// Whether `name` ends in `ending`, upper and lower case alike.
pub(super) fn ends_with(name: &str, ending: &str) -> bool {
    name.len()
        .checked_sub(ending.len())
        .and_then(|start| name.get(start..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(ending))
}

/// Compare decimal fractions as digits, without rounding to a clock's precision. Trailing
/// zeroes do not change the instant, including when the whole fraction is zero.
fn publication(text: &str) -> Option<(u64, String)> {
    let (day, time) = text.split_once('T')?;
    let day = Date::try_from(day.to_owned()).ok()?;
    if day.year < 1970 {
        return None;
    }
    let (clock, offset) = match time.strip_suffix('Z') {
        Some(clock) => (clock, 0),
        None => {
            let (clock, zone) = time.split_at(time.rfind(['+', '-'])?);
            (clock, zone_seconds(zone)?)
        }
    };
    let (clock, fraction) = match clock.split_once('.') {
        Some((whole, digits))
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) =>
        {
            (whole, digits.trim_end_matches('0'))
        }
        Some(_) => return None,
        None => (clock, ""),
    };
    let [hours, minutes, seconds] = two_digit_parts(clock)?;
    if hours > 23 || minutes > 59 || seconds > 60 {
        return None;
    }
    let published = day
        .days()
        .checked_mul(86_400)?
        .checked_add(hours * 3600 + minutes * 60 + seconds)?
        .checked_add_signed(offset.checked_neg()?)?;
    Some((published, fraction.to_owned()))
}

/// `+01:00` as `3600`.
fn zone_seconds(zone: &str) -> Option<i64> {
    let (sign, rest) = zone.split_at_checked(1)?;
    let [hours, minutes] = two_digit_parts(rest)?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    let seconds = i64::try_from(hours * 3600 + minutes * 60).ok()?;
    match sign {
        "+" => Some(seconds),
        "-" => Some(-seconds),
        _ => None,
    }
}

/// `01:02:03` as `[1, 2, 3]`.
fn two_digit_parts<const N: usize>(text: &str) -> Option<[u64; N]> {
    let mut parts = [0; N];
    let mut found = text.split(':');
    for part in &mut parts {
        let digits = found.next()?;
        if digits.len() != 2 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *part = digits.parse().ok()?;
    }
    found.next().is_none().then_some(parts)
}

/// A release as GitHub's and Forgejo's release lists name it; every other field is left aside.
#[derive(Deserialize)]
pub(super) struct RawRelease {
    pub(super) tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    published_at: Option<String>,
    #[serde(default)]
    pub(super) assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
pub(super) struct RawAsset {
    #[serde(default)]
    id: Option<u64>,
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) browser_download_url: String,
    /// GitHub's `digest`, as `sha256:<hex>`, where the host names one.
    #[serde(default)]
    digest: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
}

impl RawAsset {
    pub(super) fn file(&self) -> Asset {
        Asset {
            address: self.browser_download_url.clone(),
            size: self.size,
        }
    }

    pub(super) fn mark(&self) -> Mark {
        Mark {
            id: self.id,
            size: self.size,
            digest: self.digest.clone(),
            updated: self.updated_at.clone(),
            created: self.created_at.clone(),
            parts: None,
        }
    }
}

struct Network {
    client: Client,
    /// Empty only while the value is dropped.
    runtime: Option<Runtime>,
    answer: Duration,
    /// When the whole look-up, all its pages included, must be done.
    deadline: std::time::Instant,
}

impl Network {
    fn new(pace: &Pace, linked: bool, proxy: Option<&Proxy>) -> Result<Self, String> {
        let runtime = runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        // GitHub's API refuses a request without a program name ("User agent required" in its
        // REST API's docs); every launcher sends the same one.
        let headers = HeaderMap::from_iter([(USER_AGENT, HeaderValue::from_static("sixstar"))]);
        // A moved repository is moved in the list, not followed here.
        let mut builder = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(pace.connect)
            .default_headers(headers)
            .https_only(!cfg!(test));
        #[cfg(test)]
        if let Some(proxy) = &pace.proxy {
            builder = proxy.configure(builder);
        }
        // A build of the signed list is looked up with no address check of ours.
        if linked {
            builder = builder.dns_resolver(PublicResolver::behind(proxy));
        }
        let client = builder.build().map_err(|error| detail_of(&error))?;
        Ok(Self {
            client,
            runtime: Some(runtime),
            answer: pace.answer,
            deadline: std::time::Instant::now() + pace.answer,
        })
    }

    /// The body at `address`, up to [`MAX_ANSWER`] bytes.
    fn get(&self, address: &str, cancel: &Cancel) -> Result<Vec<u8>, LookupError> {
        let work = async {
            let send = self.client.get(address).send().await;
            let mut response =
                send.map_err(|error| connection_error(address, detail_of(&error)))?;
            if response.status() != StatusCode::OK {
                return Err(LookupError::Status {
                    address: address.to_owned(),
                    status: response.status().as_u16(),
                });
            }
            let mut body = Vec::new();
            let unreadable = |error: reqwest::Error| LookupError::Unreadable {
                address: address.to_owned(),
                detail: detail_of(&error),
                refused: false,
            };
            while let Some(piece) = response.chunk().await.map_err(unreadable)? {
                if body.len().saturating_add(piece.len()) > MAX_ANSWER {
                    return Err(LookupError::Unreadable {
                        address: address.to_owned(),
                        detail: format!("the answer is longer than {MAX_ANSWER} bytes"),
                        refused: false,
                    });
                }
                body.extend_from_slice(&piece);
            }
            Ok(body)
        };
        self.wait(cancel, work)?.unwrap_or_else(|| {
            Err(LookupError::Slow {
                address: address.to_owned(),
                limit: self.answer.as_millis(),
            })
        })
    }

    /// Waits for `work`, for at most as long as the whole look-up has left over all its pages;
    /// nothing comes back when that time ran out. A cancel ends the wait at once.
    fn wait<T>(
        &self,
        cancel: &Cancel,
        work: impl Future<Output = T>,
    ) -> Result<Option<T>, LookupError> {
        let left = self
            .deadline
            .saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        let runtime = self
            .runtime
            .as_ref()
            .expect("the runtime lives as long as the network");
        runtime.block_on(async {
            tokio::select! {
                biased;
                () = cancel.cancelled() => Err(LookupError::Cancelled),
                done = tokio::time::timeout(left, work) => Ok(done.ok()),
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

/// Why a request to `address` failed: a host the resolver refused as this computer or a private
/// network is [`LookupError::PrivateNetwork`], never a network that is down.
pub(super) fn connection_error(address: &str, detail: String) -> LookupError {
    if detail.contains(PRIVATE_NETWORK) {
        LookupError::PrivateNetwork {
            address: address.to_owned(),
        }
    } else {
        LookupError::NoConnection {
            address: address.to_owned(),
            detail,
        }
    }
}

/// The error with its causes in one line.
fn detail_of(error: &reqwest::Error) -> String {
    let mut detail = error.to_string();
    let mut cause = error.source();
    while let Some(inner) = cause {
        detail.push_str(": ");
        detail.push_str(&inner.to_string());
        cause = inner.source();
    }
    detail
}
