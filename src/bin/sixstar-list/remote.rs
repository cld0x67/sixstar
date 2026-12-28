//! The downloads: each address is one plain GET, hashed while it arrives.

use std::error::Error as _;
use std::future::Future;
use std::time::Duration;

use reqwest::header::{ACCEPT_ENCODING, HeaderMap, HeaderValue};
use reqwest::{Client, StatusCode, redirect};
use tokio::runtime::{self, Runtime};

use sixstar::engine::fetch::Sha256;

/// The largest file a list may name, as the launcher bounds it.
pub(crate) const MAX_FILE: u64 = 10_000_000_000;
/// Larger than any SHA256SUMS.txt of a real release.
const MAX_TEXT: usize = 1 << 20;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(600);
const REDIRECTS: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fetched {
    pub(crate) size: u64,
    pub(crate) sha256: Sha256,
    pub(crate) address: String,
}

pub(crate) trait Remote {
    fn fetch(&self, address: &str) -> Result<Fetched, String>;

    /// Downloads a file and keeps its bytes, for reading an archive.
    fn load(&self, address: &str) -> Result<(Fetched, Vec<u8>), String>;

    fn text(&self, address: &str) -> Result<String, String>;

    /// The text at `address` up to `limit` bytes, or `None` when the host answers that nothing is
    /// there.
    fn served(&self, address: &str, limit: usize) -> Result<Option<String>, String>;
}

pub(crate) struct Http {
    client: Client,
    /// Empty only while the value is dropped.
    runtime: Option<Runtime>,
}

impl Http {
    pub(crate) fn new() -> Result<Self, String> {
        let runtime = runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        let headers =
            HeaderMap::from_iter([(ACCEPT_ENCODING, HeaderValue::from_static("identity"))]);
        let client = Client::builder()
            .redirect(redirect::Policy::limited(REDIRECTS))
            .connect_timeout(CONNECT_TIMEOUT)
            .https_only(!cfg!(test))
            .default_headers(headers)
            .build()
            .map_err(detail_of)?;
        Ok(Self {
            client,
            runtime: Some(runtime),
        })
    }

    fn work<T>(&self, work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
        let Some(runtime) = self.runtime.as_ref() else {
            return Err("the network runtime is gone".to_owned());
        };
        runtime.block_on(async {
            match tokio::time::timeout(ANSWER_TIMEOUT, work).await {
                Ok(result) => result,
                Err(_late) => Err(format!(
                    "no whole answer within {} s",
                    ANSWER_TIMEOUT.as_secs()
                )),
            }
        })
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Http {
    /// Downloads and hashes one file, refusing a body past `limit` bytes.
    pub(crate) fn fetch_with_limit(&self, address: &str, limit: u64) -> Result<Fetched, String> {
        let client = &self.client;
        let work = async {
            let mut response = client.get(address).send().await.map_err(detail_of)?;
            if response.status() != StatusCode::OK {
                return Err(format!("{address} answered {}", response.status().as_u16()));
            }
            let mut context = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
            let mut size: u64 = 0;
            while let Some(piece) = response.chunk().await.map_err(detail_of)? {
                size = size
                    .checked_add(piece.len() as u64)
                    .filter(|size| *size <= limit)
                    .ok_or_else(|| format!("{address} is larger than {limit} bytes"))?;
                context.update(&piece);
            }
            let mut sum = [0_u8; 32];
            sum.copy_from_slice(context.finish().as_ref());
            Ok(Fetched {
                size,
                sha256: Sha256::from(sum),
                address: address.to_owned(),
            })
        };
        self.work(work)
    }

    /// Downloads and hashes one file and keeps its bytes, refusing a body past `limit` bytes.
    pub(crate) fn load_with_limit(
        &self,
        address: &str,
        limit: u64,
    ) -> Result<(Fetched, Vec<u8>), String> {
        let client = &self.client;
        let work = async {
            let mut response = client.get(address).send().await.map_err(detail_of)?;
            if response.status() != StatusCode::OK {
                return Err(format!("{address} answered {}", response.status().as_u16()));
            }
            let mut context = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
            let mut size: u64 = 0;
            let mut bytes = Vec::new();
            while let Some(piece) = response.chunk().await.map_err(detail_of)? {
                size = size
                    .checked_add(piece.len() as u64)
                    .filter(|size| *size <= limit)
                    .ok_or_else(|| format!("{address} is larger than {limit} bytes"))?;
                context.update(&piece);
                bytes.extend_from_slice(&piece);
            }
            let mut sum = [0_u8; 32];
            sum.copy_from_slice(context.finish().as_ref());
            Ok((
                Fetched {
                    size,
                    sha256: Sha256::from(sum),
                    address: address.to_owned(),
                },
                bytes,
            ))
        };
        self.work(work)
    }
}

impl Remote for Http {
    fn fetch(&self, address: &str) -> Result<Fetched, String> {
        self.fetch_with_limit(address, MAX_FILE)
    }

    fn load(&self, address: &str) -> Result<(Fetched, Vec<u8>), String> {
        self.load_with_limit(address, MAX_FILE)
    }

    fn text(&self, address: &str) -> Result<String, String> {
        self.served(address, MAX_TEXT)?
            .ok_or_else(|| format!("{address} answered {}", StatusCode::NOT_FOUND.as_u16()))
    }

    fn served(&self, address: &str, limit: usize) -> Result<Option<String>, String> {
        let client = &self.client;
        let work = async {
            let mut response = client.get(address).send().await.map_err(detail_of)?;
            match response.status() {
                StatusCode::OK => {}
                StatusCode::NOT_FOUND => return Ok(None),
                status => return Err(format!("{address} answered {}", status.as_u16())),
            }
            let mut body = Vec::new();
            while let Some(piece) = response.chunk().await.map_err(detail_of)? {
                if body.len().saturating_add(piece.len()) > limit {
                    return Err(format!("{address} is larger than {limit} bytes"));
                }
                body.extend_from_slice(&piece);
            }
            String::from_utf8(body)
                .map(Some)
                .map_err(|error| format!("{address} is not text: {error}"))
        };
        self.work(work)
    }
}

/// The error with its causes in one line, without the address a redirect may carry.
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
