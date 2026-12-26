//! A request for another build: the addresses of SixStar's issue forms on GitHub and on gtahub,
//! and the question to GitHub whether it still has SixStar's repository.

use std::time::Duration;

use reqwest::{Client, redirect};
use tokio::runtime;

/// SixStar's repository on GitHub: the page whose answer says whether GitHub still has it.
pub const GITHUB_REPO: &str = "https://github.com/cld0x67/sixstar";
/// SixStar's repository on gtahub, where the request goes when GitHub no longer has the
/// repository.
pub const GTAHUB_REPO: &str = "https://git.gtahub.st/cloudy/sixstar";
/// The issue form on GitHub that a request fills in.
pub const FORM: &str = "build-request.yml";
/// The title a request on gtahub carries.
pub const TITLE: &str = "Build request: ";
/// How long GitHub has to answer before its form opens all the same.
pub const PATIENCE: Duration = Duration::from_secs(3);

/// Which site a press opens: SixStar's repository on GitHub, or its copy on gtahub where GitHub
/// answered that it no longer has the repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    GitHub,
    Gtahub,
}

impl Site {
    /// The site a press opens for `status`, the answer of [`GITHUB_REPO`]: only an answer of 404,
    /// 410 or 451 means that GitHub no longer has the repository; every other answer, and none,
    /// opens GitHub.
    #[must_use]
    pub fn for_answer(status: Option<u16>) -> Self {
        match status {
            Some(404 | 410 | 451) => Self::Gtahub,
            _ => Self::GitHub,
        }
    }

    /// The new issue's address on this site, with `system` and, where one is known, the graphics
    /// card's model name filled in; neither carries anything else of the computer.
    #[must_use]
    pub fn address(self, system: &str, card: Option<&str>) -> String {
        match self {
            Self::GitHub => {
                let mut address = format!(
                    "{GITHUB_REPO}/issues/new?template={FORM}&system={}",
                    encode(system)
                );
                if let Some(card) = card {
                    address.push_str("&card=");
                    address.push_str(&encode(card));
                }
                address
            }
            Self::Gtahub => format!(
                "{GTAHUB_REPO}/issues/new?title={}&body={}",
                encode(TITLE),
                encode(&gtahub_body(system, card))
            ),
        }
    }

    /// Where a person goes by hand to open a request when no browser opened.
    #[must_use]
    pub fn page(self) -> String {
        let repository = match self {
            Self::GitHub => GITHUB_REPO,
            Self::Gtahub => GTAHUB_REPO,
        };
        format!("{}/issues", repository.trim_start_matches("https://"))
    }
}

/// Whether GitHub still has SixStar's repository: the status of [`GITHUB_REPO`]'s answer, or
/// `None` when no answer came within [`PATIENCE`].
#[must_use]
pub fn github_answers() -> Option<u16> {
    ask(GITHUB_REPO)
}

/// What the gtahub issue's body says: the person adds the link, and the system and, where one is
/// known, the graphics card are already filled in.
fn gtahub_body(system: &str, card: Option<&str>) -> String {
    let card = card.map_or_else(String::new, |card| format!("Graphics card: {card}\n"));
    format!("Link to the build or port:\n\nSystem: {system}\n{card}\nAnything else?\n")
}

/// `address`'s page asked for, without following a redirect, for [`PATIENCE`] at most: the status
/// of its answer, or `None` when none came.
fn ask(address: &str) -> Option<u16> {
    let runtime = runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    // A redirect is never followed, and only the test build asks a local host over HTTP.
    let client = Client::builder()
        .redirect(redirect::Policy::none())
        .https_only(!cfg!(test))
        .build()
        .ok()?;
    let answer = runtime.block_on(async {
        let send = async {
            let response = client.get(address).send().await.ok()?;
            Some(response.status().as_u16())
        };
        tokio::time::timeout(PATIENCE, send).await.ok().flatten()
    });
    // A lookup of a name cannot be ended, and dropping the runtime would wait for it.
    runtime.shutdown_background();
    answer
}

/// `value` with every byte but a letter, a digit or one of `-`, `.`, `_` and `~` written as `%`
/// and two hex digits, so that the value arrives whole as one query parameter.
fn encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::engine::test_server::{Server, head, send_whole};

    /// The card name G10 fills in: spaces, a quote, an ampersand, a hash and a letter outside
    /// ASCII.
    const CARD: &str = "AMD Radeon(TM) & \"X\" #1 ®";
    /// `CARD` with every byte outside the unreserved set encoded.
    const CARD_ENCODED: &str = "AMD%20Radeon%28TM%29%20%26%20%22X%22%20%231%20%C2%AE";

    /// `text` with each `%XX` pair read as a byte and the bytes read as UTF-8.
    fn decode(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] == b'%' {
                let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).expect("hex digits");
                decoded.push(u8::from_str_radix(hex, 16).expect("a hex byte"));
                at += 3;
            } else {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
        String::from_utf8(decoded).expect("UTF-8")
    }

    /// `address`'s query split into decoded key and value pairs.
    fn query(address: &str) -> Vec<(String, String)> {
        let (_, query) = address.split_once('?').expect("an address with a query");
        query
            .split('&')
            .map(|pair| {
                let (key, value) = pair.split_once('=').expect("a key and a value");
                (decode(key), decode(value))
            })
            .collect()
    }

    /// G10: only an answer of 404, 410 or 451 means GitHub no longer has the repository.
    #[test]
    fn only_a_gone_repository_opens_gtahub() {
        for status in [
            None,
            Some(200),
            Some(204),
            Some(301),
            Some(302),
            Some(403),
            Some(429),
            Some(500),
        ] {
            assert_eq!(Site::for_answer(status), Site::GitHub, "{status:?}");
        }
        for status in [Some(404), Some(410), Some(451)] {
            assert_eq!(Site::for_answer(status), Site::Gtahub, "{status:?}");
        }
    }

    /// G10: the GitHub address names the form, the system and the card, every value whole and
    /// nothing else; a card that is not known leaves its parameter out.
    #[test]
    fn the_github_address_fills_the_system_and_the_card() {
        assert_eq!(
            Site::GitHub.address("Linux", Some(CARD)),
            format!(
                "https://github.com/cld0x67/sixstar/issues/new?template=build-request.yml\
                 &system=Linux&card={CARD_ENCODED}"
            )
        );
        assert_eq!(
            Site::GitHub.address("Windows", None),
            "https://github.com/cld0x67/sixstar/issues/new?template=build-request.yml\
             &system=Windows"
        );
        assert_eq!(
            query(&Site::GitHub.address("Linux", Some(CARD))),
            [
                ("template".to_owned(), "build-request.yml".to_owned()),
                ("system".to_owned(), "Linux".to_owned()),
                ("card".to_owned(), CARD.to_owned()),
            ]
        );
    }

    /// G10: the gtahub address carries its title and its body whole, with the system and, where
    /// one is known, the graphics card filled in.
    #[test]
    fn the_gtahub_address_fills_the_title_and_the_body() {
        let address = Site::Gtahub.address("Linux", Some(CARD));
        assert_eq!(
            query(&address),
            [
                ("title".to_owned(), TITLE.to_owned()),
                (
                    "body".to_owned(),
                    format!(
                        "Link to the build or port:\n\nSystem: Linux\nGraphics card: {CARD}\n\n\
                         Anything else?\n"
                    ),
                ),
            ]
        );
        assert_eq!(
            query(&Site::Gtahub.address("macOS", None)),
            [
                ("title".to_owned(), TITLE.to_owned()),
                (
                    "body".to_owned(),
                    "Link to the build or port:\n\nSystem: macOS\n\nAnything else?\n".to_owned(),
                ),
            ]
        );
        assert!(address.starts_with(
            "https://git.gtahub.st/cloudy/sixstar/issues/new?title=Build%20request%3A%20&body=\
             Link%20to%20the%20build%20or%20port%3A%0A%0ASystem%3A%20Linux%0A"
        ));
    }

    /// G11: the line under the button names the site whose page was to open.
    #[test]
    fn each_site_names_where_to_go_by_hand() {
        assert_eq!(Site::GitHub.page(), "github.com/cld0x67/sixstar/issues");
        assert_eq!(Site::Gtahub.page(), "git.gtahub.st/cloudy/sixstar/issues");
    }

    /// Asks the local server at `address` once, which answers with `status` and `headers`.
    fn answer_with(status: &'static str, headers: String) -> Option<u16> {
        let server = Server::start(move |_, _, stream| {
            head(stream, status, &headers)?;
            send_whole(stream, b"")
        });
        ask(&server.address("/"))
    }

    /// G10: the page's status is read, and a redirect is no answer of its own: it is not followed.
    #[test]
    fn github_answers_a_status_and_never_follows_a_redirect() {
        let followed = Server::start(|_, _, stream| send_whole(stream, b"followed"));
        for (status, code, site) in [
            ("200 OK", 200, Site::GitHub),
            ("301 Moved Permanently", 301, Site::GitHub),
            ("302 Found", 302, Site::GitHub),
            ("403 Forbidden", 403, Site::GitHub),
            ("429 Too Many Requests", 429, Site::GitHub),
            ("500 Internal Server Error", 500, Site::GitHub),
            ("404 Not Found", 404, Site::Gtahub),
            ("410 Gone", 410, Site::Gtahub),
            ("451 Unavailable For Legal Reasons", 451, Site::Gtahub),
        ] {
            let headers = format!(
                "Location: {}\r\nContent-Length: 0\r\n",
                followed.address("/")
            );
            let answer = answer_with(status, headers);
            assert_eq!(answer, Some(code), "{status}");
            assert_eq!(Site::for_answer(answer), site, "{status}");
        }
        match followed.requests().as_slice() {
            [] => {}
            other => panic!("a redirect was followed: {other:?}"),
        }
    }

    /// G10: a connection that is refused, and a page that does not answer within three seconds,
    /// are no answer, so GitHub's form opens.
    #[test]
    fn a_refused_connection_and_silence_are_no_answer() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let address = format!("http://{}/", listener.local_addr().expect("the address"));
        drop(listener);
        let refused = ask(&address);
        assert_eq!(refused, None);
        assert_eq!(Site::for_answer(refused), Site::GitHub);

        // Must take 3 s: G10 pins how long GitHub gets before its form opens all the same.
        assert_eq!(PATIENCE, Duration::from_secs(3));
        let silent = Server::start(|_, _, _| {
            thread::sleep(Duration::from_secs(6));
            Ok(())
        });
        let asked = Instant::now();
        let answer = ask(&silent.address("/"));
        let took = asked.elapsed();
        assert_eq!(answer, None);
        assert_eq!(Site::for_answer(answer), Site::GitHub);
        assert!(took >= PATIENCE, "{took:?}");
        assert!(took < Duration::from_secs(10), "{took:?}");
    }
}
