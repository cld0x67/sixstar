//! Asks a build's repository for its newest release, as GitHub's and Forgejo's release lists
//! answer, and picks the release's one archive by what its name says, never by a name of its own.

use std::error::Error;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use reqwest::{Client, StatusCode, redirect};
use serde::Deserialize;
use tokio::runtime::{self, Runtime};

use super::{LookupError, Release};
use crate::engine::fetch::{Archive, Cancel, is_plain_name};
use crate::engine::list::{Build, Date};

/// The host whose repositories keep their releases at an API host of their own; every other host
/// is taken for a Forgejo or Gitea that keeps them below `/api/v1`.
const GITHUB: &str = "github.com";
const GITHUB_API: &str = "https://api.github.com/repos";
const FORGE_API: &str = "api/v1/repos";
/// A page of releases with their notes stays far below this.
const MAX_ANSWER: usize = 8 << 20;
/// The largest file a list may name.
const MAX_SIZE: u64 = 10_000_000_000;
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
}

impl Pace {
    pub(crate) const RELEASED: Self = Self {
        connect: Duration::from_secs(15),
        answer: Duration::from_secs(30),
        #[cfg(test)]
        door: None,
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
}

/// The newest release of the build's repository that its maker does not call a test release.
pub(crate) fn newest(pace: &Pace, build: &Build, cancel: &Cancel) -> Result<Release, LookupError> {
    let repository = &build.repository;
    let releases = releases_of(repository).ok_or_else(|| LookupError::Repository {
        repository: repository.clone(),
    })?;
    let address = pace.address(releases);
    let body = Network::new(pace)
        .map_err(|detail| LookupError::NoConnection {
            address: address.clone(),
            detail,
        })?
        .get(&address, cancel)?;
    let unreadable = |detail: String| LookupError::Unreadable {
        address: address.clone(),
        detail,
    };
    let releases: Vec<RawRelease> =
        serde_json::from_slice(&body).map_err(|error| unreadable(error.to_string()))?;
    let mut newest: Option<(u64, RawRelease)> = None;
    for release in releases {
        if release.draft || release.prerelease {
            continue;
        }
        let published = release
            .published_at
            .as_deref()
            .and_then(seconds)
            .ok_or_else(|| unreadable(format!("the release {:?} has no date", release.tag_name)))?;
        if newest.as_ref().is_none_or(|(known, _)| published > *known) {
            newest = Some((published, release));
        }
    }
    let Some((published, release)) = newest else {
        return Err(LookupError::NoRelease {
            repository: repository.clone(),
        });
    };
    if !is_plain_name(&release.tag_name) {
        return Err(LookupError::BadVersion {
            repository: repository.clone(),
            version: release.tag_name,
        });
    }
    let (asset, archive) = package(&release).map_err(|names| {
        let (build, repository, version) = (
            build.name.clone(),
            repository.clone(),
            release.tag_name.clone(),
        );
        if names.is_empty() {
            LookupError::NoArchive {
                build,
                repository,
                version,
            }
        } else {
            LookupError::SeveralArchives {
                build,
                repository,
                version,
                names,
            }
        }
    })?;
    if !(1..=MAX_SIZE).contains(&asset.size) {
        return Err(unreadable(format!(
            "the archive {:?} has {} bytes",
            asset.name, asset.size
        )));
    }
    Ok(Release {
        published,
        asset: asset.name.clone(),
        size: asset.size,
        address: asset.browser_download_url.clone(),
        archive,
        version: release.tag_name,
    })
}

/// The address of the repository's release list: `https://<host>/<owner>/<name>` as the list
/// names it.
fn releases_of(repository: &str) -> Option<String> {
    let (host, path) = repository.strip_prefix("https://")?.split_once('/')?;
    let (owner, name) = path.split_once('/')?;
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return None;
    }
    Some(if host.eq_ignore_ascii_case(GITHUB) {
        format!("{GITHUB_API}/{owner}/{name}/releases")
    } else {
        format!("https://{host}/{FORGE_API}/{owner}/{name}/releases")
    })
}

/// The release's one archive for the build and its kind; else the names of the archives it could
/// be, none when there is none.
fn package(release: &RawRelease) -> Result<(&RawAsset, Archive), Vec<String>> {
    let mut found = release.assets.iter().filter_map(|asset| {
        let (stem, archive) = archive_of(&asset.name)?;
        let mut parts = stem
            .split(|character: char| !character.is_ascii_alphanumeric())
            .map(str::to_ascii_lowercase);
        let elsewhere = parts
            .any(|part| OTHER_SYSTEMS.contains(&part.as_str()) || SOURCE.contains(&part.as_str()));
        (!elsewhere).then_some((asset, archive))
    });
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => Err(Vec::new()),
        (Some(first), Some(second)) => Err([first, second]
            .into_iter()
            .chain(found)
            .map(|(asset, _)| asset.name.clone())
            .collect()),
    }
}

/// The name without its archive ending, and the kind of archive that ending names.
fn archive_of(name: &str) -> Option<(&str, Archive)> {
    let &(ending, archive) = ENDINGS
        .iter()
        .filter(|(ending, _)| ends_with(name, ending))
        .max_by_key(|(ending, _)| ending.len())?;
    Some((name.get(..name.len() - ending.len())?, archive))
}

/// Whether `name` ends in `ending`, upper and lower case alike.
fn ends_with(name: &str, ending: &str) -> bool {
    name.len()
        .checked_sub(ending.len())
        .and_then(|start| name.get(start..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(ending))
}

/// Seconds since 1970 of a time as the forges write it: `2026-12-16T01:11:11Z`, also with a
/// fraction of a second or an offset such as `+01:00`.
fn seconds(text: &str) -> Option<u64> {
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
    let clock = clock
        .split_once('.')
        .map_or(clock, |(whole, _fraction)| whole);
    let [hours, minutes, seconds] = two_digit_parts(clock)?;
    if hours > 23 || minutes > 59 || seconds > 60 {
        return None;
    }
    day.days()
        .checked_mul(86_400)?
        .checked_add(hours * 3600 + minutes * 60 + seconds)?
        .checked_add_signed(offset.checked_neg()?)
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
struct RawRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

struct Network {
    client: Client,
    /// Empty only while the value is dropped.
    runtime: Option<Runtime>,
    answer: Duration,
}

impl Network {
    fn new(pace: &Pace) -> Result<Self, String> {
        let runtime = runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        // GitHub's API refuses a request without a program name ("User agent required" in its
        // REST API's docs); every launcher sends the same one.
        let headers = HeaderMap::from_iter([(USER_AGENT, HeaderValue::from_static("sixstar"))]);
        // A moved repository is moved in the list, not followed here.
        let client = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(pace.connect)
            .default_headers(headers)
            .https_only(!cfg!(test))
            .build()
            .map_err(|error| detail_of(&error))?;
        Ok(Self {
            client,
            runtime: Some(runtime),
            answer: pace.answer,
        })
    }

    /// The body at `address`, up to [`MAX_ANSWER`] bytes.
    fn get(&self, address: &str, cancel: &Cancel) -> Result<Vec<u8>, LookupError> {
        let work = async {
            let send = self.client.get(address).send().await;
            let mut response = send.map_err(|error| LookupError::NoConnection {
                address: address.to_owned(),
                detail: detail_of(&error),
            })?;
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
            };
            while let Some(piece) = response.chunk().await.map_err(unreadable)? {
                if body.len().saturating_add(piece.len()) > MAX_ANSWER {
                    return Err(LookupError::Unreadable {
                        address: address.to_owned(),
                        detail: format!("the answer is longer than {MAX_ANSWER} bytes"),
                    });
                }
                body.extend_from_slice(&piece);
            }
            Ok(body)
        };
        let runtime = self
            .runtime
            .as_ref()
            .expect("the runtime lives as long as the network");
        runtime.block_on(async {
            tokio::select! {
                biased;
                () = cancel.cancelled() => Err(LookupError::Cancelled),
                done = tokio::time::timeout(self.answer, work) => {
                    done.unwrap_or_else(|_late| Err(LookupError::Slow {
                        address: address.to_owned(),
                        limit: self.answer.as_millis(),
                    }))
                }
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
