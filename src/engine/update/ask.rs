//! The requests to one host: two small files at a time, each as a plain request.

use std::error::Error;

use reqwest::{Client, StatusCode, redirect};
use tokio::runtime::{self, Runtime};

use super::Pace;
use crate::engine::fetch::Cancel;
use crate::engine::list::{MAX_LIST, MAX_SIGNATURE};

pub(super) const LIST_FILE: &str = "sixstar.json";
const SIGNATURE_ENDING: &str = ".minisig";

/// A list and its signature.
pub(super) type Pair = (Vec<u8>, Vec<u8>);

/// A game started, or the caller is gone.
#[derive(Debug)]
pub(super) struct Cancelled;

pub(super) struct Network {
    client: Client,
    /// Empty only while the value is dropped.
    runtime: Option<Runtime>,
    pace: Pace,
}

impl Network {
    pub(super) fn new(pace: &Pace) -> Result<Self, String> {
        let runtime = runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        // A redirect is never followed: the hosts serve the files where they are asked for.
        let client = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(pace.connect)
            .https_only(!cfg!(test))
            .build()
            .map_err(|error| detail_of(&error))?;
        Ok(Self {
            client,
            runtime: Some(runtime),
            pace: pace.clone(),
        })
    }

    /// A list and its signature from the host, as they came; the text of what went wrong when the
    /// host sent not both.
    pub(super) fn pair(
        &self,
        host: &str,
        file: &str,
        cancel: &Cancel,
    ) -> Result<Result<Pair, String>, Cancelled> {
        let list = match self.get(&format!("{host}{file}"), MAX_LIST, cancel)? {
            Ok(list) => list,
            Err(detail) => return Ok(Err(detail)),
        };
        let address = format!("{host}{file}{SIGNATURE_ENDING}");
        Ok(self
            .get(&address, MAX_SIGNATURE, cancel)?
            .map(|signature| (list, signature)))
    }

    /// The body at `address`, cut after `limit` bytes and one more, which the list's own checks
    /// refuse.
    fn get(
        &self,
        address: &str,
        limit: usize,
        cancel: &Cancel,
    ) -> Result<Result<Vec<u8>, String>, Cancelled> {
        let answer = self.pace.answer;
        let work = async {
            let send = self.client.get(address).send().await;
            let mut response = send.map_err(|error| detail_of(&error))?;
            if response.status() != StatusCode::OK {
                return Err(format!("{address} answered {}", response.status().as_u16()));
            }
            let mut body = Vec::new();
            while body.len() <= limit
                && let Some(piece) = response.chunk().await.map_err(|error| detail_of(&error))?
            {
                let room = limit.saturating_add(1).saturating_sub(body.len());
                body.extend(piece.iter().take(room));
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
                () = cancel.cancelled() => Err(Cancelled),
                done = tokio::time::timeout(answer, work) => Ok(done.unwrap_or_else(|_late| {
                    let limit = answer.as_millis();
                    Err(format!("{address} sent no whole answer within {limit} ms"))
                })),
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

/// The name under which a host keeps the list that hands over from `key` to the next one: the key
/// number as `minisign` writes it in the public key's comment, `sixstar-key-299152D06432C099.json`.
pub(super) fn handover_file(key: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(12);
    let (mut bits, mut held) = (0_u32, 0_u32);
    for letter in key.bytes().take(16) {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = ((bits << 6) | u32::from(value)) & 0xff_ffff;
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push(u8::try_from((bits >> held) & 0xff).ok()?);
        }
    }
    // Two bytes name the algorithm, the eight after them are the key number, lowest first.
    let number: [u8; 8] = bytes.get(2..10)?.try_into().ok()?;
    let number = u64::from_le_bytes(number);
    Some(format!("sixstar-key-{number:016X}.json"))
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
