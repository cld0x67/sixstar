//! Choosing a folder or a file in the desktop's own window, through the desktop portal's
//! `org.freedesktop.portal.FileChooser` on the session bus, and opening a folder in the desktop's
//! file manager.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use zbus::blocking::connection::Builder;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::{Flags, Type};
use zbus::names::{InterfaceName, MemberName};
use zbus::zvariant::{Fd, ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{MatchRule, Message, OwnedMatchRule};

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
        let builder = match &self.address {
            None => Builder::session()?,
            Some(address) => Builder::address(address.as_str())?,
        };
        let connection = builder.method_timeout(OPEN_PATIENCE).build()?;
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
        let all = MessageIterator::from(&connection);
        let mut rules = vec![listen(&connection, &expected)?, owner_changes(&connection)?];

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
        };
        let mut options: HashMap<&str, Value<'_>> = HashMap::from([
            ("handle_token", Value::from(token.as_str())),
            ("modal", Value::from(true)),
        ]);
        if save {
            options.insert(
                "current_name",
                Value::from(suggested.unwrap_or(crate::engine::list::export::FILE_NAME)),
            );
        } else {
            options.insert("directory", Value::from(directory));
        }
        if let Some(folder) = start_in {
            let mut bytes = folder.as_os_str().as_bytes().to_vec();
            bytes.push(0);
            options.insert("current_folder", Value::from(bytes));
        }
        let reply = connection.call_method(
            Some(DESTINATION),
            OBJECT,
            Some("org.freedesktop.portal.FileChooser"),
            if save { "SaveFile" } else { "OpenFile" },
            &("", title, options),
        )?;
        let handle: OwnedObjectPath = reply.body().deserialize()?;
        if handle.as_str() != expected {
            // A portal older than the handle token names its own object.
            rules.push(listen(&connection, handle.as_str())?);
        }
        window.opened(&connection, &handle)?;
        for message in all {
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
                    let (code, results): (u32, HashMap<String, OwnedValue>) =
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
        let builder = match &self.address {
            None => Builder::session()?,
            Some(address) => Builder::address(address.as_str())?,
        };
        let connection = builder.method_timeout(OPEN_PATIENCE).build()?;
        let shown = connection.call_method(
            Some(FILE_MANAGER),
            FILE_MANAGER_OBJECT,
            Some(FILE_MANAGER),
            "ShowFolders",
            &(vec![file_uri(folder)], String::new()),
        );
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
        let all = MessageIterator::from(&connection);
        let mut rules = vec![listen(&connection, &expected)?, owner_changes(&connection)?];
        let options: HashMap<&str, Value<'_>> =
            HashMap::from([("handle_token", Value::from(token.as_str()))]);
        let reply = connection.call_method(
            Some(DESTINATION),
            OBJECT,
            Some(OPEN_URI),
            "OpenDirectory",
            &("", Fd::from(&file), options),
        )?;
        let handle: OwnedObjectPath = reply.body().deserialize()?;
        if handle.as_str() != expected {
            rules.push(listen(&connection, handle.as_str())?);
        }
        for message in all {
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
                    let (code, _results): (u32, HashMap<String, OwnedValue>) =
                        message.body().deserialize()?;
                    return match code {
                        0 => Ok(()),
                        code => Err(PortalError::Ended(code)),
                    };
                }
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
        let Shown::Open(connection, request) = self.put(Shown::GivenUp) else {
            return Ok(());
        };
        // The launcher's own thread calls this, and a portal that hangs would keep it waiting for
        // a reply.
        let close = Message::method_call(request.as_str(), "Close")?
            .destination(DESTINATION)?
            .interface(REQUEST)?
            .with_flags(Flags::NoReplyExpected)?
            .build(&())?;
        connection.send(&close)?;
        // No answer comes from a closed window: this ends the wait for one.
        connection.close()
    }

    fn opened(
        &self,
        connection: &Connection,
        request: &OwnedObjectPath,
    ) -> Result<(), zbus::Error> {
        match self.put(Shown::Open(connection.clone(), request.clone())) {
            Shown::GivenUp => self.close(),
            Shown::NotYet | Shown::Open(..) => Ok(()),
        }
    }

    fn put(&self, shown: Shown) -> Shown {
        let mut now = self.0.lock().expect("a window's state poisoned");
        std::mem::replace(&mut *now, shown)
    }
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
fn owner_changes(connection: &Connection) -> Result<MessageIterator, zbus::Error> {
    let rule: OwnedMatchRule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS)?
        .interface(BUS)?
        .member("NameOwnerChanged")?
        .arg(0, DESTINATION)?
        .build()
        .into();
    MessageIterator::for_match_rule(rule, connection, Some(4))
}

fn listen(connection: &Connection, object: &str) -> Result<MessageIterator, zbus::Error> {
    let rule: OwnedMatchRule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(REQUEST)?
        .member("Response")?
        .path(object.to_owned())?
        .build()
        .into();
    MessageIterator::for_match_rule(rule, connection, Some(4))
}

fn first_path(results: &HashMap<String, OwnedValue>) -> Result<PathBuf, PortalError> {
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
}
