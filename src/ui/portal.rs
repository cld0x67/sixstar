//! Choosing a folder or a file in the desktop's own window, through the desktop portal's
//! `org.freedesktop.portal.FileChooser` on the session bus, and opening a folder in the desktop's
//! file manager.

use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::num::NonZeroUsize;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use zbus::connection::Builder;
use zbus::message::{Flags, Type};
use zbus::names::{InterfaceName, MemberName};
use zbus::{
    Connection, Fd, MatchRule, Message, MessageStream, ObjectPath, OwnedMatchRule, OwnedObjectPath,
    OwnedVariant, Variant,
};

use crate::engine::host_environment;
use crate::ui::screen::{Choice, Which};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const OBJECT: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";
const BUS: &str = "org.freedesktop.DBus";
const FILE_MANAGER: &str = "org.freedesktop.FileManager1";
const FILE_MANAGER_OBJECT: &str = "/org/freedesktop/FileManager1";
const OPEN_URI: &str = "org.freedesktop.portal.OpenURI";
/// How long the portal gets to open its window; the person then takes as long as they like.
const OPEN_PATIENCE: Duration = Duration::from_secs(25);
/// How long an opener may stay in the foreground without an error before the browser counts as
/// opened: some `xdg-open` wrappers wait for the browser to end.
const OPENER_PATIENCE: Duration = Duration::from_secs(3);
/// How many messages each match rule's stream queues before the bus's traffic waits for it.
const MATCH_QUEUE: NonZeroUsize = NonZeroUsize::new(4).expect("four is not zero");

static TOKENS: AtomicU32 = AtomicU32::new(0);

/// The desktop portal of one session bus.
#[derive(Debug, Clone)]
pub struct Portal {
    /// `None` is the session's own bus.
    address: Option<String>,
}

/// Why no window to choose in could be shown, or no file manager opened the folder.
#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    #[error("the desktop portal cannot be reached: {0}")]
    Bus(#[from] zbus::Error),
    #[error("the desktop portal ended the choice with code {0}")]
    Ended(u32),
    #[error("the session bus closed before the desktop portal answered")]
    Gone,
    #[error("the desktop portal answered {0:?}, which is no local file")]
    NotAFile(String),
    #[error("no file manager opened {0}")]
    NotOpened(String),
    #[error("no browser opened {0}")]
    NoBrowser(String),
}

impl Portal {
    /// The portal of the session this program runs in.
    #[must_use]
    pub fn session() -> Self {
        Self { address: None }
    }

    /// The portal on the bus at a D-Bus address, such as `unix:path=/run/user/1000/bus`.
    #[must_use]
    pub fn at(address: String) -> Self {
        Self {
            address: Some(address),
        }
    }

    /// Shows the desktop's window to choose what `choice` names, starting in `start_in`, and waits
    /// until the person chose one or closed it, which gives `None`. Blocks for as long as the
    /// window is open, so it belongs on a thread other than the window's.
    ///
    /// # Errors
    ///
    /// A [`PortalError`] when no portal answers or it shows no window.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the caller hands over the choice it sends"
    )]
    pub fn choose(
        &self,
        choice: Choice,
        start_in: Option<&Path>,
    ) -> Result<Option<PathBuf>, PortalError> {
        self.choose_in(&Window::default(), &choice, start_in)
    }

    /// As [`Self::choose`], in `window`, which another thread can close: that ends the wait too.
    pub(crate) fn choose_in(
        &self,
        window: &Window,
        choice: &Choice,
        start_in: Option<&Path>,
    ) -> Result<Option<PathBuf>, PortalError> {
        zbus::block_on(self.choose_in_async(window, choice, start_in))
    }

    async fn choose_in_async(
        &self,
        window: &Window,
        choice: &Choice,
        start_in: Option<&Path>,
    ) -> Result<Option<PathBuf>, PortalError> {
        let builder = match &self.address {
            None => Builder::session(),
            Some(address) => Builder::address(address.as_str()),
        };
        let connection = builder.method_timeout(OPEN_PATIENCE).build().await?;
        let token = format!(
            "sixstar{}_{}",
            std::process::id(),
            TOKENS.fetch_add(1, Ordering::Relaxed)
        );
        // The portal answers on an object named after the caller and the token. Listening starts
        // before the call, or an answer that comes at once is missed.
        let sender = connection.unique_name().map_or_else(String::new, |name| {
            name.trim_start_matches(':').replace('.', "_")
        });
        let expected = format!("{OBJECT}/request/{sender}/{token}");
        // Every message that reaches this connection, read in one place; the rules below only
        // ask the bus to send the two kinds this waits for.
        let mut all = MessageStream::from(&connection);
        let mut rules = vec![
            listen(&connection, &expected).await?,
            owner_changes(&connection).await?,
        ];

        // The names of the rows the choice is for.
        let (title, directory, save, suggested) = match choice {
            Choice::Slot(Which::Folder) => ("Game folder", true, false, None),
            Choice::Slot(Which::Exe) => ("Game exe", false, false, None),
            Choice::DataFolder => (
                "Data folder (existing files stay in the old one)",
                true,
                false,
                None,
            ),
            Choice::ExtraFolder => ("Extra folders", true, false, None),
            Choice::ModFile => ("Choose a mod file", false, false, None),
            Choice::ModFolder => ("Choose a mod folder", true, false, None),
            Choice::ExportSave => ("Export settings", false, true, None),
            Choice::ReportSave => (
                "Save report",
                false,
                true,
                Some(crate::engine::watch::ZIP_NAME),
            ),
            Choice::SettingsFile => ("Import settings", false, false, None),
            Choice::SaveSet { name } => ("Export save set", false, true, Some(name.as_str())),
            Choice::SaveArchive => ("Import save set", false, false, None),
            Choice::SaveFolder => ("Import save set folder", true, false, None),
            // PLACEHOLDER(copy)
            Choice::MoveInFolder => ("Choose the other port's folder", true, false, None),
        };
        let mut options: HashMap<&str, Variant<'_>> = HashMap::from([
            ("handle_token", Variant::from(token.as_str())),
            ("modal", Variant::from(true)),
        ]);
        if save {
            options.insert(
                "current_name",
                Variant::from(suggested.unwrap_or(crate::engine::list::export::FILE_NAME)),
            );
        } else {
            options.insert("directory", Variant::from(directory));
        }
        if let Some((name, extension)) = choice.file_filter() {
            // a(sa(us)): a name and (type 0, glob) patterns; "All files" second keeps every
            // file choosable.
            let kinds = case_globs(extension)
                .into_iter()
                .map(|pattern| (0_u32, pattern))
                .collect();
            let filters = vec![
                (name.to_owned(), kinds),
                ("All files".to_owned(), vec![(0_u32, "*".to_owned())]),
            ];
            options.insert("filters", Variant::from(filters));
        }
        if let Some(folder) = start_in {
            let mut bytes = folder.as_os_str().as_bytes().to_vec();
            bytes.push(0);
            options.insert("current_folder", Variant::from(bytes));
        }
        let reply = connection
            .call_method(
                Some(DESTINATION),
                OBJECT,
                Some("org.freedesktop.portal.FileChooser"),
                if save { "SaveFile" } else { "OpenFile" },
                &("", title, options),
            )
            .await?;
        let handle: OwnedObjectPath = reply.body().deserialize()?;
        if handle.as_str() != expected {
            // A portal older than the handle token names its own object.
            rules.push(listen(&connection, handle.as_str()).await?);
        }
        window.opened(&connection, &handle).await?;
        while let Some(message) = all.next().await {
            let message = message?;
            let header = message.header();
            if header.message_type() != Type::Signal {
                continue;
            }
            let member = header.member().map(MemberName::as_str);
            let interface = header.interface().map(InterfaceName::as_str);
            match (interface, member) {
                (Some(REQUEST), Some("Response"))
                    if header.path().map(ObjectPath::as_str) == Some(handle.as_str()) =>
                {
                    let (code, results): (u32, HashMap<String, OwnedVariant>) =
                        message.body().deserialize()?;
                    return match code {
                        0 => first_path(&results).map(Some),
                        1 => Ok(None),
                        code => Err(PortalError::Ended(code)),
                    };
                }
                // A portal that ended while its window was open never answers.
                (Some(BUS), Some("NameOwnerChanged")) => {
                    let (name, _old, new): (String, String, String) =
                        message.body().deserialize()?;
                    if name == DESTINATION && new.is_empty() {
                        return Err(PortalError::Gone);
                    }
                }
                _ => {}
            }
        }
        drop(rules);
        Err(PortalError::Gone)
    }

    /// Opens `folder` in the desktop's file manager, beside the window: the file manager's own
    /// `org.freedesktop.FileManager1` where the desktop has one, else the portal's
    /// `OpenDirectory`. Blocks until the opener answered, so it belongs on a thread other than the
    /// window's.
    ///
    /// # Errors
    ///
    /// A [`PortalError`] when no file manager answered or opened the folder.
    pub fn open_folder(&self, folder: &Path) -> Result<(), PortalError> {
        zbus::block_on(self.open_folder_async(folder))
    }

    async fn open_folder_async(&self, folder: &Path) -> Result<(), PortalError> {
        let builder = match &self.address {
            None => Builder::session(),
            Some(address) => Builder::address(address.as_str()),
        };
        let connection = builder.method_timeout(OPEN_PATIENCE).build().await?;
        let shown = connection
            .call_method(
                Some(FILE_MANAGER),
                FILE_MANAGER_OBJECT,
                Some(FILE_MANAGER),
                "ShowFolders",
                &(vec![file_uri(folder)], String::new()),
            )
            .await;
        if shown.is_ok() {
            return Ok(());
        }
        // No file manager of its own on the bus: the portal opens the folder's directory.
        let file = File::open(folder)
            .map_err(|error| PortalError::NotOpened(format!("{}: {error}", folder.display())))?;
        let token = format!(
            "sixstar{}_{}",
            std::process::id(),
            TOKENS.fetch_add(1, Ordering::Relaxed)
        );
        let sender = connection.unique_name().map_or_else(String::new, |name| {
            name.trim_start_matches(':').replace('.', "_")
        });
        let expected = format!("{OBJECT}/request/{sender}/{token}");
        let all = MessageStream::from(&connection);
        let mut rules = vec![
            listen(&connection, &expected).await?,
            owner_changes(&connection).await?,
        ];
        let options: HashMap<&str, Variant<'_>> =
            HashMap::from([("handle_token", Variant::from(token.as_str()))]);
        let reply = connection
            .call_method(
                Some(DESTINATION),
                OBJECT,
                Some(OPEN_URI),
                "OpenDirectory",
                &("", Fd::from(&file), options),
            )
            .await?;
        let handle: OwnedObjectPath = reply.body().deserialize()?;
        if handle.as_str() != expected {
            rules.push(listen(&connection, handle.as_str()).await?);
        }
        await_opened(&handle, all, rules, folder_opened).await
    }

    /// Opens `address` in the person's browser: the desktop's portal where it opened it, else
    /// `xdg-open`, which gets the environment [`host_environment::current`] gives a program of
    /// the host.
    ///
    /// # Errors
    ///
    /// A [`PortalError`] when neither the portal nor `xdg-open` opened it.
    pub fn open_address(&self, address: &str) -> Result<(), PortalError> {
        open_with(address, |address| self.open_uri(address), xdg_open)
    }

    /// Asks the desktop's portal to open `address` through its `OpenURI.OpenURI`.
    fn open_uri(&self, address: &str) -> Result<(), PortalError> {
        zbus::block_on(self.open_uri_async(address))
    }

    async fn open_uri_async(&self, address: &str) -> Result<(), PortalError> {
        let builder = match &self.address {
            None => Builder::session(),
            Some(address) => Builder::address(address.as_str()),
        };
        let connection = builder.method_timeout(OPEN_PATIENCE).build().await?;
        let token = format!(
            "sixstar{}_{}",
            std::process::id(),
            TOKENS.fetch_add(1, Ordering::Relaxed)
        );
        let sender = connection.unique_name().map_or_else(String::new, |name| {
            name.trim_start_matches(':').replace('.', "_")
        });
        let expected = format!("{OBJECT}/request/{sender}/{token}");
        let all = MessageStream::from(&connection);
        let mut rules = vec![
            listen(&connection, &expected).await?,
            owner_changes(&connection).await?,
        ];
        let options: HashMap<&str, Variant<'_>> =
            HashMap::from([("handle_token", Variant::from(token.as_str()))]);
        let reply = connection
            .call_method(
                Some(DESTINATION),
                OBJECT,
                Some(OPEN_URI),
                "OpenURI",
                &("", address, options),
            )
            .await?;
        let handle: OwnedObjectPath = reply.body().deserialize()?;
        if handle.as_str() != expected {
            rules.push(listen(&connection, handle.as_str()).await?);
        }
        await_opened(&handle, all, rules, browser_opened).await
    }
}

/// Opens `address` through `portal`, and where that did not, through `fallback`. When both fail,
/// the fallback's error is the one returned.
fn open_with(
    address: &str,
    portal: impl FnOnce(&str) -> Result<(), PortalError>,
    fallback: impl FnOnce(&str) -> Result<(), PortalError>,
) -> Result<(), PortalError> {
    if portal(address).is_ok() {
        return Ok(());
    }
    fallback(address)
}

/// Opens `address` with `xdg-open`, in the environment [`host_environment::current`] gives a
/// program of the host.
fn xdg_open(address: &str) -> Result<(), PortalError> {
    run_opener(
        OsStr::new("xdg-open"),
        address,
        &host_environment::current(),
    )
}

/// Runs `program` with `address` as its one argument, in `environment` alone. A program that
/// exits with an error is a browser that did not open; one that stays in the foreground past
/// [`OPENER_PATIENCE`] without an error counts as opened, and is left running and waited on so
/// that it ends no browser and leaves no zombie.
fn run_opener(
    program: &OsStr,
    address: &str,
    environment: &BTreeMap<OsString, OsString>,
) -> Result<(), PortalError> {
    let failed = |error: std::io::Error| {
        PortalError::NoBrowser(format!("{}: {error}", Path::new(program).display()))
    };
    let mut child = Command::new(program)
        .arg(address)
        .env_clear()
        .envs(environment)
        .spawn()
        .map_err(failed)?;
    let deadline = Instant::now() + OPENER_PATIENCE;
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            return if status.success() {
                Ok(())
            } else {
                Err(PortalError::NoBrowser(format!(
                    "{} exited with {status}",
                    Path::new(program).display()
                )))
            };
        }
        if Instant::now() >= deadline {
            // The browser runs on: wait for it on a thread of its own, for the program's lifetime
            // or until it ends, so that it is never killed and never stays a zombie.
            thread::spawn(move || {
                drop(child.wait());
            });
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
}

/// The portal's answer to `OpenDirectory`: code 0 opened the folder, and any other code or the
/// portal's end is an error.
fn folder_opened(code: u32) -> Result<(), PortalError> {
    if code == 0 {
        Ok(())
    } else {
        Err(PortalError::Ended(code))
    }
}

/// The portal's answer to `OpenURI`: code 0 opened the address and code 1 is the person closing
/// its chooser, which is an answer too: nothing opens, nothing failed, and `xdg-open` is not
/// asked. Any other code is the portal ending in error.
fn browser_opened(code: u32) -> Result<(), PortalError> {
    match code {
        0 | 1 => Ok(()),
        code => Err(PortalError::Ended(code)),
    }
}

/// Waits for the portal's answer to the request at `handle`, keeping `rules` alive meanwhile:
/// `answered` turns its response code into the answer, and the portal's end is an error.
async fn await_opened(
    handle: &OwnedObjectPath,
    mut all: MessageStream,
    rules: Vec<MessageStream>,
    answered: fn(u32) -> Result<(), PortalError>,
) -> Result<(), PortalError> {
    while let Some(message) = all.next().await {
        let message = message?;
        let header = message.header();
        if header.message_type() != Type::Signal {
            continue;
        }
        let member = header.member().map(MemberName::as_str);
        let interface = header.interface().map(InterfaceName::as_str);
        match (interface, member) {
            (Some(REQUEST), Some("Response"))
                if header.path().map(ObjectPath::as_str) == Some(handle.as_str()) =>
            {
                let (code, _results): (u32, HashMap<String, OwnedVariant>) =
                    message.body().deserialize()?;
                return answered(code);
            }
            (Some(BUS), Some("NameOwnerChanged")) => {
                let (name, _old, new): (String, String, String) = message.body().deserialize()?;
                if name == DESTINATION && new.is_empty() {
                    return Err(PortalError::Gone);
                }
            }
            _ => {}
        }
    }
    drop(rules);
    Err(PortalError::Gone)
}

/// A window of the desktop to choose in, held to close it while another thread waits for its
/// answer.
#[derive(Debug, Default)]
pub(crate) struct Window(Mutex<Shown>);

#[derive(Debug, Default)]
enum Shown {
    #[default]
    NotYet,
    /// The portal closes it on a call to its request.
    Open(Connection, OwnedObjectPath),
    GivenUp,
}

impl Window {
    /// Closes the window, one that has yet to open once it does.
    pub(crate) fn close(&self) -> Result<(), zbus::Error> {
        zbus::block_on(self.close_async())
    }

    async fn close_async(&self) -> Result<(), zbus::Error> {
        let Shown::Open(connection, request) = self.put(Shown::GivenUp) else {
            return Ok(());
        };
        // The launcher's own thread calls this, and a portal that hangs would keep it waiting for
        // a reply.
        let close = Message::method_call(request.as_str(), "Close")
            .destination(DESTINATION)
            .interface(REQUEST)
            .with_flags(Flags::NO_REPLY_EXPECTED)
            .build(&())?;
        connection.send(&close).await?;
        // No answer comes from a closed window: this ends the wait for one.
        connection.close().await
    }

    async fn opened(
        &self,
        connection: &Connection,
        request: &OwnedObjectPath,
    ) -> Result<(), zbus::Error> {
        match self.put(Shown::Open(connection.clone(), request.clone())) {
            Shown::GivenUp => self.close_async().await,
            Shown::NotYet | Shown::Open(..) => Ok(()),
        }
    }

    fn put(&self, shown: Shown) -> Shown {
        let mut now = self.0.lock().expect("a window's state poisoned");
        std::mem::replace(&mut *now, shown)
    }
}

/// The globs of `extension` in every case, lower case first: the portal's globs match the case
/// they are written in, and `*.exe` must find `GAME.EXE` too.
fn case_globs(extension: &str) -> Vec<String> {
    let letters: Vec<char> = extension.chars().collect();
    let count = u32::try_from(letters.len()).map_or(1, |len| 1_u32.wrapping_shl(len));
    (0..count)
        .map(|raised| {
            let mut pattern = String::from("*.");
            for (at, letter) in letters.iter().enumerate() {
                if raised & (1 << at) == 0 {
                    pattern.push(*letter);
                } else {
                    pattern.extend(letter.to_uppercase());
                }
            }
            pattern
        })
        .collect()
}

/// The `file://` address of a local folder, its other characters escaped.
fn file_uri(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte == b'/' || byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
        {
            uri.push(char::from(byte));
        } else {
            uri.push('%');
            uri.push(char::from(HEX[usize::from(byte >> 4)]));
            uri.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
    }
    uri
}

/// The bus's signal that the portal's name changed hands, or was given up.
async fn owner_changes(connection: &Connection) -> Result<MessageStream, zbus::Error> {
    let rule: OwnedMatchRule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS)
        .interface(BUS)
        .member("NameOwnerChanged")
        .arg(0, DESTINATION)
        .build()?
        .into();
    MessageStream::for_match_rule(rule, connection, Some(MATCH_QUEUE)).await
}

async fn listen(connection: &Connection, object: &str) -> Result<MessageStream, zbus::Error> {
    let rule: OwnedMatchRule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(REQUEST)
        .member("Response")
        .path(object.to_owned())
        .build()?
        .into();
    MessageStream::for_match_rule(rule, connection, Some(MATCH_QUEUE)).await
}

fn first_path(results: &HashMap<String, OwnedVariant>) -> Result<PathBuf, PortalError> {
    let uris: Vec<String> = results
        .get("uris")
        .and_then(|uris| Vec::<String>::try_from(uris.try_clone().ok()?).ok())
        .unwrap_or_default();
    let uri = uris.into_iter().next().unwrap_or_default();
    path_of(&uri).ok_or(PortalError::NotAFile(uri))
}

/// The local path a `file://` address names, its escapes undone byte by byte.
fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut input = path.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let high = char::from(input.next()?).to_digit(16)?;
            let low = char::from(input.next()?).to_digit(16)?;
            bytes.push(u8::try_from(high * 16 + low).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_address_becomes_its_path_byte_for_byte() {
        assert_eq!(
            path_of("file:///mnt/my%20games/f%C3%BCr/%FF.exe"),
            Some(PathBuf::from(OsString::from_vec(
                b"/mnt/my games/f\xc3\xbcr/\xff.exe".to_vec()
            )))
        );
        assert_eq!(path_of("file://localhost/a"), Some(PathBuf::from("/a")));
        assert_eq!(path_of("https://example.org/a"), None);
        assert_eq!(path_of("file://other-host/a"), None);
        assert_eq!(path_of("file:///a%2"), None);
        assert_eq!(path_of("file:///a%zz"), None);
    }

    #[test]
    fn a_folder_becomes_its_escaped_file_address() {
        assert_eq!(
            file_uri(Path::new("/mnt/my games/für")),
            "file:///mnt/my%20games/f%C3%BCr"
        );
        assert_eq!(
            file_uri(Path::new("/data/game/cache")),
            "file:///data/game/cache"
        );
    }

    #[test]
    fn the_portal_opens_the_address_and_a_fallback_comes_only_when_it_did_not() {
        let calls = std::cell::RefCell::new(Vec::new());
        let opened = open_with(
            "https://example.org/a",
            |address| {
                calls.borrow_mut().push(format!("portal {address}"));
                Ok(())
            },
            |address| {
                calls.borrow_mut().push(format!("xdg-open {address}"));
                Ok(())
            },
        );
        opened.expect("the portal opened the address");
        assert_eq!(calls.into_inner(), ["portal https://example.org/a"]);

        let calls = std::cell::RefCell::new(Vec::new());
        let opened = open_with(
            "https://example.org/a",
            |address| {
                calls.borrow_mut().push(format!("portal {address}"));
                Err(PortalError::Ended(2))
            },
            |address| {
                calls.borrow_mut().push(format!("xdg-open {address}"));
                Ok(())
            },
        );
        opened.expect("xdg-open opened the address");
        assert_eq!(
            calls.into_inner(),
            [
                "portal https://example.org/a",
                "xdg-open https://example.org/a",
            ]
        );

        let failed = open_with(
            "https://example.org/a",
            |_| Err(PortalError::Ended(2)),
            |_| Err(PortalError::NoBrowser("none".to_owned())),
        );
        let error = failed.expect_err("neither opened the address");
        assert!(matches!(error, PortalError::NoBrowser(_)));
    }

    /// A browser chooser the person closed (portal answer 1) is an answer: nothing opens, no
    /// error shows and `xdg-open` is not asked; a portal that ended in error falls back as before,
    /// and the directory opener still treats a closed dialog as an error.
    #[test]
    fn a_closed_browser_chooser_opens_nothing_and_no_fallback() {
        for (code, falls_back) in [(0, false), (1, false), (2, true)] {
            let asked = std::cell::Cell::new(false);
            let opened = open_with(
                "https://example.org/a",
                |_| browser_opened(code),
                |_| {
                    asked.set(true);
                    Ok(())
                },
            );
            opened.expect("the portal's answer");
            assert_eq!(
                asked.get(),
                falls_back,
                "xdg-open asked for answer {code}: {}",
                asked.get()
            );
        }
        folder_opened(0).expect("code 0 opened the folder");
        assert!(matches!(folder_opened(1), Err(PortalError::Ended(1))));
    }

    /// A script as an opener writes the address it got and its environment below `$OUT`.
    #[test]
    fn xdg_open_gets_the_address_alone_in_the_hosts_environment() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().expect("a scratch folder");
        let opener = folder.path().join("opener");
        let dump = folder.path().join("dump");
        fs::write(
            &opener,
            "#!/bin/sh\nprintf '%s\\n' \"$1\" > \"$OUT\"\n/usr/bin/env >> \"$OUT\"\n",
        )
        .expect("write the opener");
        fs::set_permissions(&opener, fs::Permissions::from_mode(0o755))
            .expect("make the opener runnable");
        let environment = BTreeMap::from([
            (OsString::from("OUT"), dump.as_os_str().to_os_string()),
            (OsString::from("ONLY"), OsString::from("this")),
        ]);
        run_opener(
            opener.as_os_str(),
            "https://example.org/a?b=c",
            &environment,
        )
        .expect("the opener ran");
        let text = fs::read_to_string(&dump).expect("the environment dump");
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("https://example.org/a?b=c"));
        let carried: Vec<&str> = lines.collect();
        assert!(carried.contains(&"ONLY=this"), "{carried:?}");
        if std::env::var_os("PATH").is_some() {
            assert!(
                !carried.iter().any(|line| line.starts_with("PATH=")),
                "{carried:?}"
            );
        }

        fs::write(&opener, "#!/bin/sh\nexit 3\n").expect("write a failing opener");
        let failed = run_opener(opener.as_os_str(), "https://example.org/", &environment);
        let error = failed.expect_err("an opener that exited with 3");
        assert!(matches!(error, PortalError::NoBrowser(_)));
    }

    /// An `xdg-open` that stays in the foreground without an error (as some browser wrappers do)
    /// counts as opened after a few seconds, keeps running, and is reaped when it ends.
    #[test]
    fn an_opener_in_the_foreground_counts_as_opened_and_leaves_no_zombie() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        // Must take OPENER_PATIENCE: the finding pins "a few seconds" before the browser counts
        // as opened. The opener exits after 10 s, longer than the bound, so the old wait for its
        // status fails this test within seconds instead of hanging.
        let folder = tempfile::tempdir().expect("a scratch folder");
        let opener = folder.path().join("opener");
        let dump = folder.path().join("pid");
        fs::write(&opener, "#!/bin/sh\necho $$ > \"$OUT\"\nexec sleep 10\n")
            .expect("write the opener");
        fs::set_permissions(&opener, fs::Permissions::from_mode(0o755))
            .expect("make the opener runnable");
        let environment = BTreeMap::from([
            (OsString::from("OUT"), dump.as_os_str().to_os_string()),
            (
                OsString::from("PATH"),
                std::env::var_os("PATH").unwrap_or_default(),
            ),
        ]);
        let started = Instant::now();
        run_opener(opener.as_os_str(), "https://example.org/a", &environment)
            .expect("a browser left running opened the address");
        let took = started.elapsed();
        assert!(took >= OPENER_PATIENCE, "{took:?}");
        assert!(took < OPENER_PATIENCE + Duration::from_secs(5), "{took:?}");
        let pid: i32 = fs::read_to_string(&dump)
            .expect("the opener's pid")
            .trim()
            .parse()
            .expect("a process id");
        let proc_pid = Path::new("/proc").join(pid.to_string());
        assert!(proc_pid.exists(), "the opener was ended");
        let killed = Command::new("kill")
            .arg("-9")
            .arg(pid.to_string())
            .status()
            .expect("kill the test's opener");
        assert!(killed.success());
        let end = Instant::now() + Duration::from_secs(10);
        while proc_pid.exists() {
            assert!(
                Instant::now() < end,
                "the opener's process was left as a zombie"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
